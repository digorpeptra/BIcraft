//! Visuals answered from user-defined aggregations (`preview_user_aggs.rs`) over the fake
//! Snowflake account (synthetic rows): an aggregation table built to hold the detail table's
//! sums, counts, minimums and maximums gives a visual the same values as the detail table, and
//! the visual's note and the Performance analyzer's query detail name the table that answered.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Session;
use crate::refresh::SnowflakeTokenSource;
use crate::refresh::snowflake_tests::fake_snowflake::{Account, FakeServer, FakeTable};
use crate::tempdir::TempDir;

const HOST: &str = "uagg-acct.snowflakecomputing.com";
const TOKEN: &str = "uagg-snowflake-pat-0000";

const QUERY: &str = "let\n    Source = Snowflake.Databases(\"uagg-acct.snowflakecomputing.com\", \"COMPUTE_WH\", [Implementation = \"2.0\"]),\n    \
     SALES_Database = Source{[Name = \"SALES\", Kind = \"Database\"]}[Data],\n    \
     PUBLIC_Schema = SALES_Database{[Name = \"PUBLIC\", Kind = \"Schema\"]}[Data],\n    \
     ORDERS_Table = PUBLIC_Schema{[Name = \"ORDERS\", Kind = \"Table\"]}[Data]\nin\n    ORDERS_Table";

/// ID, QTY, REGION, AMOUNT: blanks in QTY and AMOUNT, a region whose amounts are all blank.
const ROWS: &[(i64, Option<i64>, &str, Option<&str>)] = &[
    (1, Some(1), "North", Some("10.00")),
    (2, Some(5), "North", Some("20.00")),
    (3, Some(2), "South", Some("30.00")),
    (4, Some(7), "South", Some("40.00")),
    (5, None, "South", None),
    (6, Some(3), "East", None),
    (7, Some(9), "North", Some("5.50")),
];

/// The aggregation of [`ROWS`] by region: sum, count and maximum of AMOUNT, rows, minimum QTY.
const AGG_M: &str = "#table(type table [AggRegion = text, AggSum = number, AggCount = Int64.Type, \
     AggRows = Int64.Type, AggMax = number, AggMinQty = Int64.Type], \
     {{\"North\", 35.5, 3, 3, 20, 1}, {\"South\", 70, 2, 3, 40, 2}, {\"East\", null, 0, 1, null, 3}})";

const MEASURES: &[(&str, &str)] = &[
    ("Total", "SUM(Orders[AMOUNT])"),
    ("Rows", "COUNTROWS(Orders)"),
    ("Avg", "AVERAGE(Orders[AMOUNT])"),
    ("Cnt", "COUNT(Orders[AMOUNT])"),
    ("Hi", "MAX(Orders[AMOUNT])"),
    ("Lo", "MIN(Orders[QTY])"),
    (
        "Share",
        "DIVIDE(SUM(Orders[AMOUNT]), CALCULATE(SUM(Orders[AMOUNT]), ALL(Orders)))",
    ),
];

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn account() -> Account {
    let cells = ROWS
        .iter()
        .map(|(id, qty, region, amount)| {
            vec![
                json!(id.to_string()),
                qty.map_or(Value::Null, |q| json!(q.to_string())),
                json!(region),
                amount.map_or(Value::Null, |a| json!(a)),
            ]
        })
        .collect();
    let mut tables = HashMap::new();
    tables.insert(
        "SALES.PUBLIC.ORDERS".to_string(),
        FakeTable::new(
            &[
                ("ID", "fixed", Some(18), Some(0)),
                ("QTY", "fixed", Some(18), Some(0)),
                ("REGION", "text", None, None),
                ("AMOUNT", "fixed", Some(12), Some(2)),
            ],
            cells,
        ),
    );
    // the rows `QTY >= 3` keeps
    let mut filtered = HashMap::new();
    let kept = ROWS
        .iter()
        .enumerate()
        .filter(|(_, r)| r.1.is_some_and(|q| q >= 3))
        .map(|(i, _)| i)
        .collect();
    filtered.insert("\"QTY\" >= ?|3".to_string(), kept);
    Account {
        token: TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        filtered,
        ..Account::default()
    }
}

fn connect(s: &mut Session, server: &FakeServer) {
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
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
}

/// Orders (DirectQuery, the detail table) many-to-one Regions (Import), Agg (Import, `AGG_M`)
/// many-to-one Regions, and a page of table visuals of `visuals`' fields: the session and the
/// visuals' names.
fn session(dir: &TempDir, visuals: &[Value]) -> (Session, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "UAgg"}));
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
    for (name, expr) in MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Orders", "name": name, "expression": expr}),
        );
    }
    run(
        &mut s,
        "table.set_storage_mode",
        json!({"table": "Orders", "mode": "directQuery"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Regions", "m": "#table(type table [REGION = text], {{\"North\"}, {\"South\"}, {\"East\"}})"}),
    );
    run(&mut s, "table.import", json!({"name": "Agg", "m": AGG_M}));
    for from in ["Orders[REGION]", "Agg[AggRegion]"] {
        run(
            &mut s,
            "relationship.add",
            json!({"from": from, "to": "Regions[REGION]"}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut names = Vec::new();
    for fields in visuals {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        names.push(v);
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "UAgg"}));
    (s, names)
}

/// Agg's columns mapped to Orders (`without`: columns whose mapping is removed), at `precedence`.
fn aggregate(s: &mut Session, table: &str, precedence: u32, without: &[&str]) {
    let columns: Vec<Value> = [
        ("AggRegion", "groupBy", Some("REGION")),
        ("AggSum", "sum", Some("AMOUNT")),
        ("AggCount", "count", Some("AMOUNT")),
        ("AggRows", "countTableRows", None),
        ("AggMax", "max", Some("AMOUNT")),
        ("AggMinQty", "min", Some("QTY")),
    ]
    .into_iter()
    .map(|(c, summ, base)| {
        if without.contains(&c) {
            json!({"column": c, "summarization": "none"})
        } else {
            json!({"column": c, "summarization": summ, "base_table": "Orders", "base_column": base})
        }
    })
    .collect();
    run(
        s,
        "table.set_aggregations",
        json!({"table": table, "precedence": precedence, "columns": columns}),
    );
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

/// The rows of an answer.
fn rows(d: &Value) -> Value {
    d["rows"].clone()
}

/// Whether two answers' rows hold the same values (numbers within rounding).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// A table by Orders' region (GroupBy-based) of every covered measure and implicit
/// aggregation, and the same by Regions' region (relationship-based).
fn covered_visuals() -> Vec<Value> {
    let values = [
        "[Total]",
        "[Rows]",
        "[Avg]",
        "[Cnt]",
        "[Hi]",
        "[Lo]",
        "Sum(Orders[AMOUNT])",
        "Avg(Orders[AMOUNT])",
        "CountNonNull(Orders[AMOUNT])",
        "Max(Orders[AMOUNT])",
    ];
    ["Orders[REGION]", "Regions[REGION]"]
        .iter()
        .map(|group| {
            let mut f = vec![json!({"role": "Values", "field": group})];
            f.extend(values.iter().map(|v| json!({"role": "Values", "field": v})));
            json!(f)
        })
        .collect()
}

/// A visual gives the same values with and without the aggregation table, grouped by the detail
/// table's column (GroupBy-based) or by a dimension (relationship-based); its note and the
/// Performance analyzer's query detail name the aggregation table that answered.
#[test]
fn a_covered_visual_gives_the_detail_values_from_the_aggregation_table() {
    let dir = TempDir::new("engine-user-aggs-hit");
    let server = FakeServer::start(account());
    let (mut s, names) = session(&dir, &covered_visuals());
    connect(&mut s, &server);
    let detail: Vec<Value> = names.iter().map(|v| data(&s, v)).collect();
    for d in &detail {
        assert_eq!(d["status"], "ok", "{d}");
        assert!(d.get("aggregations").is_none(), "{d}");
    }
    aggregate(&mut s, "Agg", 0, &[]);
    for (v, before) in names.iter().zip(&detail) {
        let d = data(&s, v);
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(d["aggregations"]["hit"], true, "{d}");
        assert_eq!(d["aggregations"]["tables"], json!(["Agg"]), "{d}");
        assert!(
            d["aggregations"]["values"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["table"] == "Agg"),
            "{d}"
        );
        assert!(
            same(&rows(before), &rows(&d)),
            "{v}:\ndetail {before}\nagg    {d}"
        );
        assert_eq!(before["columns"], d["columns"], "{v}");
    }
    run(&mut s, "perf.start", json!({}));
    let out = run(&mut s, "perf.refresh", json!({}));
    for e in out["visuals"].as_array().unwrap() {
        assert_eq!(e["detail"]["aggregations"]["tables"], json!(["Agg"]), "{e}");
    }
}

/// The detail table's source cannot be queried (its connector is not allowed): a covered
/// visual is still answered, from the aggregation table, and an uncovered one gives the
/// DirectQuery table's reason.
#[test]
fn a_covered_visual_is_answered_without_the_detail_source() {
    let dir = TempDir::new("engine-user-aggs-offline");
    let mut visuals = covered_visuals();
    visuals
        .push(json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Share]"}]));
    let (mut s, names) = session(&dir, &visuals);
    aggregate(&mut s, "Agg", 0, &[]);
    let covered = data(&s, &names[0]);
    assert_eq!(covered["status"], "ok", "{covered}");
    assert_eq!(covered["aggregations"]["hit"], true, "{covered}");
    let north = covered["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[0] == "North")
        .unwrap();
    // Total, Rows of North
    assert_eq!(north[1].as_f64(), Some(35.5), "{covered}");
    assert_eq!(north[2].as_f64(), Some(3.0), "{covered}");
    let missed = data(&s, &names[2]);
    assert_ne!(missed["status"], "ok", "{missed}");
    assert!(missed.to_string().contains("DirectQuery"), "{missed}");
    assert_eq!(missed["aggregations"]["hit"], false, "{missed}");
}

/// AVERAGE is answered as Sum over Count when both are mapped; without the Count, the average
/// reads the detail table while the sum still hits (Learn decides each subquery on its own). By
/// Regions' region (relationship-based): a GroupBy-based hit takes every value or none.
#[test]
fn average_is_sum_over_count_and_misses_without_the_count() {
    let dir = TempDir::new("engine-user-aggs-avg");
    let server = FakeServer::start(account());
    let fields = json!([{"role": "Values", "field": "Regions[REGION]"}, {"role": "Values", "field": "[Avg]"},
                        {"role": "Values", "field": "[Total]"}]);
    let (mut s, names) = session(&dir, &[fields]);
    connect(&mut s, &server);
    let detail = data(&s, &names[0]);
    aggregate(&mut s, "Agg", 0, &[]);
    let d = data(&s, &names[0]);
    assert_eq!(d["aggregations"]["values"][0]["table"], "Agg", "{d}");
    assert!(same(&rows(&detail), &rows(&d)), "{detail}\n{d}");
    aggregate(&mut s, "Agg", 0, &["AggCount"]);
    let d = data(&s, &names[0]);
    let values = &d["aggregations"]["values"];
    assert!(values[0]["missed"].is_string(), "{d}");
    assert_eq!(values[1]["table"], "Agg", "{d}");
    assert!(same(&rows(&detail), &rows(&d)), "{detail}\n{d}");
}

/// A filter on a column the aggregation table neither groups by nor reaches misses: the visual
/// reads the detail table and the note says why.
#[test]
fn a_filter_on_an_uncovered_column_misses() {
    let dir = TempDir::new("engine-user-aggs-filter");
    let server = FakeServer::start(account());
    let fields =
        json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Total]"}]);
    let (mut s, names) = session(&dir, &[fields]);
    run(
        &mut s,
        "visual.filter",
        json!({"page": "Main", "visual": names[0], "field": "Orders[QTY]", "op": ">=", "value": 3}),
    );
    connect(&mut s, &server);
    let detail = data(&s, &names[0]);
    aggregate(&mut s, "Agg", 0, &[]);
    let d = data(&s, &names[0]);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["aggregations"]["hit"], false, "{d}");
    assert!(d["aggregations"]["reasons"].to_string().contains("QTY"), "{d}");
    assert!(same(&rows(&detail), &rows(&d)), "{detail}\n{d}");
}

/// Of two aggregation tables that answer a visual, the one of higher precedence does.
#[test]
fn the_higher_precedence_answers() {
    let dir = TempDir::new("engine-user-aggs-precedence");
    let fields =
        json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Total]"}]);
    let (mut s, names) = session(&dir, &[fields]);
    run(&mut s, "table.import", json!({"name": "Agg2", "m": AGG_M}));
    aggregate(&mut s, "Agg", 5, &[]);
    aggregate(&mut s, "Agg2", 10, &[]);
    let d = data(&s, &names[0]);
    assert_eq!(d["aggregations"]["tables"], json!(["Agg2"]), "{d}");
    aggregate(&mut s, "Agg", 20, &[]);
    let d = data(&s, &names[0]);
    assert_eq!(d["aggregations"]["tables"], json!(["Agg"]), "{d}");
}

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
    ("Own rows", "COUNTROWS()"),
    ("Avg", "AVERAGE(Orders[AMOUNT])"),
    ("Cnt", "COUNT(Orders[AMOUNT])"),
    ("Hi", "MAX(Orders[AMOUNT])"),
    ("Lo", "MIN(Orders[QTY])"),
    (
        "Share",
        "DIVIDE(SUM(Orders[AMOUNT]), CALCULATE(SUM(Orders[AMOUNT]), ALL(Orders)))",
    ),
    ("Spread", "[Total] - [Cnt]"),
    ("Margin", "[Total] - SUM(Orders[QTY])"),
    ("Zero", "COALESCE(SUM(Orders[AMOUNT]), 0)"),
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
        json!({"name": "Regions", "m": "#table(type table [REGION = text, CODE = Int64.Type], {{\"North\", 1}, {\"South\", 2}, {\"East\", 3}})"}),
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
        "[Own rows]",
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

/// Orders related to the regions by a second, inactive relationship, whose keys the regions lack in part: both are limited,
/// the orders being queried live and the regions imported, so no "(Blank)" region stands for them, whichever table answers.
#[test]
fn an_aggregation_table_shows_no_blank_member_that_the_detail_table_has_not() {
    let dir = TempDir::new("engine-user-aggs-inactive");
    let server = FakeServer::start(account());
    let by =
        |m: &str| json!([{"role": "Values", "field": "Regions[REGION]"}, {"role": "Values", "field": m}]);
    let (mut s, names) = session(&dir, &[by("[Zero]"), by("[Total]")]);
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Orders[QTY]", "to": "Regions[CODE]", "active": false}),
    );
    connect(&mut s, &server);
    let blank = |d: &Value| d["rows"].as_array().unwrap().iter().any(|r| r[0].is_null());
    let detail: Vec<Value> = names.iter().map(|v| data(&s, v)).collect();
    assert_eq!(
        (blank(&detail[0]), blank(&detail[1])),
        (false, false),
        "{detail:?}"
    );
    aggregate(&mut s, "Agg", 0, &[]);
    for (v, before) in names.iter().zip(&detail) {
        let d = data(&s, v);
        assert_eq!(d["aggregations"]["hit"], true, "{d}");
        assert!(
            same(&rows(before), &rows(&d)),
            "{v}:\ndetail {before}\nagg    {d}"
        );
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

/// A server's reader held to a role on the detail table reads that table's rows, never the
/// aggregation table's sums over every row: no visual is answered from it, no query reads it, and
/// the model it is told of has none.
#[test]
fn a_reader_under_model_roles_gets_no_aggregation_over_hidden_rows() {
    let dir = TempDir::new("engine-user-aggs-roles");
    let server = FakeServer::start(account());
    let fields =
        json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Total]"}]);
    let (mut s, names) = session(&dir, &[fields]);
    run(&mut s, "role.add", json!({"name": "Big"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Big", "table": "Orders", "filter_expression": "[QTY] >= 7"}),
    );
    connect(&mut s, &server);
    aggregate(&mut s, "Agg", 0, &[]);
    let everyone = data(&s, &names[0]);
    assert_eq!(everyone["aggregations"]["hit"], true, "{everyone}");
    let _scope = crate::call_scope::served_roles(Some(crate::call_scope::ServedRoles {
        roles: vec!["Big".into()],
        user: "reader".into(),
        custom_data: None,
    }));
    let d = data(&s, &names[0]);
    assert_eq!(rows(&d), json!([["North", 5.5], ["South", 40]]), "{d}");
    // the source's own count of rows and the statement sent to it are not told
    assert_eq!(d["direct_query"]["tables"], json!([{"table": "Orders"}]), "{d}");
    for q in ["EVALUATE Agg", "EVALUATE ROW(\"x\", SUM(Agg[AggSum]))"] {
        let r = s.execute("dax.evaluate", &json!({"query": q}));
        assert!(r.is_err(), "{q}: {r:?}");
    }
    assert!(s.execute("table.rows", &json!({"table": "Agg"})).is_err());
    let tables = run(&mut s, "dax.evaluate", json!({"query": "EVALUATE INFO.TABLES()"}));
    assert!(!tables.to_string().contains("\"Agg\""), "{tables}");
    assert!(tables.to_string().contains("\"Orders\""), "{tables}");
}

/// Under roles a DirectQuery table's visuals keep the roles' rows whatever could be sent to the
/// source for them: a filter, a top N (of the rows the roles keep, not of every row).
#[test]
fn a_direct_query_visual_under_roles_keeps_their_rows() {
    let dir = TempDir::new("engine-direct-query-roles");
    let server = FakeServer::start(account());
    let fields =
        || json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Total]"}]);
    let (mut s, names) = session(&dir, &[fields(), fields(), fields()]);
    run(&mut s, "role.add", json!({"name": "Low"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Low", "table": "Orders", "filter_expression": "[QTY] <= 5"}),
    );
    for (visual, filter) in [
        (&names[1], json!({"field": "Orders[QTY]", "op": ">=", "value": 3})),
        (
            &names[2],
            json!({"field": "Orders[REGION]", "top": 1, "by": "Sum(Orders[AMOUNT])"}),
        ),
    ] {
        let mut p = filter;
        p["page"] = json!("Main");
        p["visual"] = json!(visual);
        run(&mut s, "visual.filter", p);
    }
    connect(&mut s, &server);
    // every row: South sells the most
    assert_eq!(rows(&data(&s, &names[2])), json!([["South", 70]]));
    // the author's View as
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["Low"]}),
    );
    // rows 1, 2, 3 and 6: North 30, South 30, East blank
    assert_eq!(rows(&data(&s, &names[0])), json!([["North", 30], ["South", 30]]));
    assert_eq!(rows(&data(&s, &names[1])), json!([["North", 20]]));
    let top = rows(&data(&s, &names[2])).to_string();
    assert!(top.contains("30") && !top.contains("70"), "{top}");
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

/// A measure of several aggregations is answered part by part, as Learn's subqueries: whole from
/// the aggregation table when it holds every part, else each part from where it is held.
#[test]
fn a_measure_of_several_aggregations_is_answered_part_by_part() {
    let dir = TempDir::new("engine-user-aggs-parts");
    let server = FakeServer::start(account());
    let field = |f: &str| json!({"role": "Values", "field": f});
    let visuals: Vec<Value> = [
        ["Regions[REGION]", "[Spread]"],
        ["Orders[REGION]", "[Spread]"],
        ["Regions[REGION]", "[Margin]"],
        ["Orders[REGION]", "[Margin]"],
    ]
    .iter()
    .map(|fs| Value::Array(fs.iter().map(|f| field(f)).collect()))
    .collect();
    let (mut s, names) = session(&dir, &visuals);
    connect(&mut s, &server);
    let detail: Vec<Value> = names.iter().map(|v| data(&s, v)).collect();
    aggregate(&mut s, "Agg", 0, &[]);
    let got: Vec<Value> = names.iter().map(|v| data(&s, v)).collect();
    for (d, g) in detail.iter().zip(&got) {
        assert_eq!(g["status"], "ok", "{g}");
        assert!(same(&rows(d), &rows(g)), "{d}\n{g}");
    }
    for g in &got[..2] {
        assert_eq!(g["aggregations"]["values"][0]["table"], "Agg", "{g}");
        assert!(g.get("direct_query").is_none(), "{g}");
    }
    let parts = &got[2]["aggregations"]["values"][0]["parts"];
    let part = |what: &str| {
        let all = parts.as_array().unwrap();
        all.iter().find(|p| p["value"] == what).unwrap().clone()
    };
    assert_eq!(part("SUM(Orders[AMOUNT])")["table"], "Agg", "{parts}");
    assert!(part("SUM(Orders[QTY])")["missed"].is_string(), "{parts}");
    // the group columns of a GroupBy-based hit do not filter the detail table: no part hits
    assert_eq!(got[3]["aggregations"]["hit"], false, "{}", got[3]);
}

fn ask(s: &mut Session, q: &str) -> Result<Value, String> {
    s.execute("dax.evaluate", &json!({"query": q}))
}

/// `dax.evaluate` reads the aggregation table when it answers the whole query, without the detail
/// table's source, and gives the detail table's answer under the query's own column names.
#[test]
fn a_query_is_answered_from_the_aggregation_table() {
    let queries = [
        "EVALUATE SUMMARIZECOLUMNS(Orders[REGION], \"t\", [Total], \"a\", [Avg], \"s\", [Spread]) ORDER BY Orders[REGION]",
        "EVALUATE SUMMARIZECOLUMNS(Regions[REGION], \"t\", SUM(Orders[AMOUNT]), \"n\", COUNTROWS(Orders)) ORDER BY [t] DESC",
        "DEFINE MEASURE Orders[Rest] = [Total] - CALCULATE([Total], Orders[REGION] = \"North\") \
         EVALUATE ROW(\"r\", [Rest]) EVALUATE TOPN(1, VALUES(Orders[REGION]), [Hi])",
    ];
    let dir = TempDir::new("engine-user-aggs-query");
    let server = FakeServer::start(account());
    let (mut s, _) = session(&dir, &[]);
    connect(&mut s, &server);
    let detail: Vec<Value> = queries.iter().map(|q| ask(&mut s, q).unwrap()).collect();
    assert!(detail.iter().all(|d| d.get("aggregations").is_none()));
    // the same model with no connector allowed: only the aggregation table can answer
    let offline = TempDir::new("engine-user-aggs-query-offline");
    let (mut s, _) = session(&offline, &[]);
    aggregate(&mut s, "Agg", 0, &[]);
    for (q, want) in queries.iter().zip(&detail) {
        let got = ask(&mut s, q).unwrap();
        assert!(same(&want["results"], &got["results"]), "{q}\n{want}\n{got}");
        assert_eq!(got["aggregations"]["hit"], true, "{got}");
        assert_eq!(got["aggregations"]["tables"], json!(["Agg"]), "{got}");
    }
    // one value the table does not hold, or the detail table read itself: all of it misses
    for (q, why) in [
        (
            "EVALUATE ROW(\"t\", [Total], \"m\", [Margin])",
            "SUM(Orders[QTY])",
        ),
        // counted by row: the aggregation table has fewer
        (
            "EVALUATE SUMMARIZECOLUMNS(Orders[REGION], \"t\", [Total], \"b\", COUNTBLANK(Orders[REGION]) + 1)",
            "Orders",
        ),
        (
            "EVALUATE ROW(\"t\", [Total], \"q\", COUNTROWS(FILTER(Orders, Orders[QTY] > 2)))",
            "Orders",
        ),
    ] {
        let e = ask(&mut s, q).unwrap_err();
        assert!(e.contains("DirectQuery"), "{e}");
        connect(&mut s, &server);
        let got = ask(&mut s, q).unwrap();
        assert_eq!(got["aggregations"]["hit"], false, "{got}");
        assert!(got["aggregations"].to_string().contains(why), "{got}");
        run(&mut s, "view.set_direct_query", json!({"allow_connectors": []}));
    }
}

/// A calculated table that no refresh has computed reads the model's measure, not the one the query gives its name to, where an
/// aggregation table answers the query too (G596).
#[test]
fn a_calculated_table_beside_an_aggregation_table_reads_the_models_measure() {
    let dir = TempDir::new("engine-user-aggs-calculated");
    let (mut s, _) = session(&dir, &[]);
    aggregate(&mut s, "Agg", 0, &[]);
    let regions =
        json!({"table": "Regions", "name": "Regions listed", "expression": "COUNTROWS(ALL(Regions))"});
    run(&mut s, "measure.add", regions);
    let zones = "ADDCOLUMNS(DATATABLE(\"Zone\", STRING, {{\"North\"}, {\"South\"}, {\"East\"}}), \"Of\", [Regions listed])";
    let made = json!({"source_type": "calculated", "expression": zones});
    run(&mut s, "table.add", json!({"name": "Zones", "partition": made}));
    for from in ["Orders[REGION]", "Agg[AggRegion]"] {
        run(
            &mut s,
            "relationship.add",
            json!({"from": from, "to": "Zones[Zone]"}),
        );
    }
    let q = "DEFINE MEASURE Regions[Regions listed] = 100 \
             EVALUATE SUMMARIZECOLUMNS(Zones[Of], \"t\", [Total])";
    let got = ask(&mut s, q).unwrap();
    assert_eq!(got["aggregations"]["hit"], true, "{got}");
    let rows = got["results"][0]["rows"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["Zones[Of]"] == 3), "{got}");
    assert!(rows.iter().all(|r| r["Zones[Of]"] != 100), "{got}");
}

/// A calculated column not refreshed yet is the model's, whichever measures the query answered from the aggregation table
/// defines: it took the query's expression, 7 for 1.
#[test]
fn a_calculated_column_does_not_follow_the_measures_of_a_query_answered_from_aggregations() {
    let dir = TempDir::new("engine-user-aggs-calculated");
    let server = FakeServer::start(account());
    let (mut s, _) = session(&dir, &[]);
    connect(&mut s, &server);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Regions", "name": "Number", "expression": "1"}),
    );
    let column = json!({"table": "Regions", "name": "Made", "data_type": "int64", "expression": "[Number]"});
    run(&mut s, "column.add", column);
    aggregate(&mut s, "Agg", 0, &[]);
    let q = "DEFINE MEASURE Regions[Number] = 7 \
             EVALUATE ROW(\"t\", [Total], \"n\", [Number], \"c\", MAX(Regions[Made]))";
    let got = ask(&mut s, q).unwrap();
    assert_eq!(got["aggregations"]["hit"], true, "{got}");
    let row = &got["results"][0]["rows"][0];
    assert_eq!((&row["[n]"], &row["[c]"]), (&json!(7), &json!(1)), "{got}");
}

/// A query's answer as [`Session::execute_text`] writes it, checked against the text of the value
/// [`Session::execute`] gives (but the time each took).
fn ask_text(s: &mut Session, q: &str) -> Value {
    let params = json!({"query": q});
    let timeless = |text: &str| {
        let (before, after) = text.split_once("\"elapsed_ms\":").unwrap();
        format!(
            "{before}{}",
            after.trim_start_matches(|c: char| c.is_ascii_digit())
        )
    };
    // (the first run may read the source, and says so)
    s.execute("dax.evaluate", &params).unwrap();
    let value = s.execute("dax.evaluate", &params).unwrap();
    let text = s.execute_text("dax.evaluate", &params).unwrap();
    assert_eq!(timeless(&text), timeless(&value.to_string()), "{q}");
    serde_json::from_str(&text).unwrap()
}

/// A query answered as text gives what it gives as a value: read from the aggregation table, under
/// the query's own column names, and read again from the detail table when the aggregation table
/// that should answer holds no loaded data.
#[test]
fn a_query_as_text_is_answered_from_either_table() {
    // (a column named twice, two results, one without a row, a name to escape)
    let queries = [
        "EVALUATE SUMMARIZECOLUMNS(Orders[REGION], \"t\", [Total], \"a \"\"b\", [Avg]) ORDER BY Orders[REGION] DESC",
        "EVALUATE SUMMARIZECOLUMNS(Regions[REGION], \"n\", COUNTROWS(Orders)) ORDER BY [n] DESC, Regions[REGION] \
         EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Orders[REGION], \"t\", [Total]), Orders[REGION] = \"none\")",
    ];
    let unrelated = [
        queries[0],
        "EVALUATE ROW(\"n\", [Rows], \"t\", [Total]) \
         EVALUATE SUMMARIZECOLUMNS(Orders[REGION], \"hi\", [Hi]) ORDER BY [hi]",
    ];
    let dir = TempDir::new("engine-user-aggs-text");
    let server = FakeServer::start(account());
    let (mut s, _) = session(&dir, &[]);
    connect(&mut s, &server);
    let detail: Vec<Value> = queries.iter().map(|q| ask_text(&mut s, q)).collect();
    let detail_unrelated: Vec<Value> = unrelated.iter().map(|q| ask_text(&mut s, q)).collect();
    assert!(detail.iter().all(|d| d.get("aggregations").is_none()));
    assert_eq!(detail[0]["results"][0]["rows"][0]["Orders[REGION]"], "South");
    aggregate(&mut s, "Agg", 0, &[]);
    for (q, want) in queries.iter().zip(&detail) {
        let got = ask_text(&mut s, q);
        assert!(same(&want["results"], &got["results"]), "{q}\n{want}\n{got}");
        assert_eq!(got["aggregations"]["hit"], true, "{got}");
    }
    // a second aggregation table, never loaded, comes first (related to nothing: the blank row of a
    // table it is related to would need its keys)
    let unread = "let Source = Sql.Database(\"server.example\", \"shop\") in Source{[Schema=\"dbo\",Item=\"Agg\"]}[Data]";
    run(
        &mut s,
        "table.add",
        json!({"name": "Agg2", "partition": {"source_type": "m", "expression": unread}}),
    );
    for (name, ty) in [
        ("AggRegion", "string"),
        ("AggSum", "double"),
        ("AggCount", "int64"),
        ("AggRows", "int64"),
        ("AggMax", "double"),
        ("AggMinQty", "int64"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Agg2", "name": name, "data_type": ty, "source_column": name}),
        );
    }
    aggregate(&mut s, "Agg2", 10, &[]);
    for (q, want) in unrelated.iter().zip(&detail_unrelated) {
        let got = ask_text(&mut s, q);
        assert!(same(&want["results"], &got["results"]), "{q}\n{want}\n{got}");
        let note = &got["aggregations"];
        assert_eq!(note["hit"], false, "{got}");
        assert!(note.to_string().contains(super::FAILED), "{got}");
    }
}

/// A function that reads the rows of a column's table, or the table a reference belongs to, is not
/// asked of an aggregation table, whose rows are others.
#[test]
fn what_reads_a_tables_rows_reads_the_detail_table() {
    let dir = TempDir::new("engine-user-aggs-rows");
    let (mut s, _) = session(&dir, &[]);
    let columns = json!([
        {"column": "AggRegion", "summarization": "groupBy", "base_table": "Orders", "base_column": "REGION"},
        {"column": "AggRows", "summarization": "groupBy", "base_table": "Orders", "base_column": "ID"},
        {"column": "AggMinQty", "summarization": "groupBy", "base_table": "Orders", "base_column": "QTY"},
        {"column": "AggSum", "summarization": "sum", "base_table": "Orders", "base_column": "AMOUNT"},
    ]);
    run(
        &mut s,
        "table.set_aggregations",
        json!({"table": "Agg", "precedence": 0, "columns": columns}),
    );
    let got = ask(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Orders[ID], Orders[QTY], \"t\", [Total])",
    )
    .unwrap();
    assert_eq!(got["aggregations"]["hit"], true, "{got}");
    // no connector is allowed: the detail table cannot be read
    for t in [
        "ROW(\"n\", COUNTROWS(TABLEOF(Orders[REGION])))",
        "ROW(\"n\", COUNTROWS(TABLEOF([Rows])))",
        "LINEST(Orders[QTY], Orders[ID])",
        "ADDCOLUMNS(VALUES(Orders[ID]), \"p\", PATH(Orders[ID], Orders[QTY]))",
    ] {
        let e = ask(&mut s, &format!("EVALUATE ROW(\"t\", [Total]) EVALUATE {t}")).unwrap_err();
        assert!(e.contains("DirectQuery"), "{t}: {e}");
    }
}

/// A role on the table that both the sales and their aggregation table lead to: the aggregation table answers, with the sums of
/// the rows the role keeps. It does not where its key is not said to be that of the sales, for a role on the sales themselves,
/// which does not reach it, nor for a server's reader, whom it is closed to.
#[test]
fn an_aggregation_table_answers_under_a_role_that_filters_both() {
    let dir = TempDir::new("engine-user-aggs-roles");
    let mut account = account();
    let south = ROWS.iter().enumerate().filter(|(_, r)| r.2 == "South");
    let south: Vec<usize> = south.map(|(i, _)| i).collect();
    account.filtered.insert("\"REGION\" IN (?)|South".into(), south);
    let server = FakeServer::start(account);
    let field = |f: &str| json!({"role": "Values", "field": f});
    let fields = |a: &str, b: &str| Value::Array(vec![field(a), field(b)]);
    let (mut s, names) = session(
        &dir,
        &[
            fields("Regions[REGION]", "[Total]"),
            fields("Regions[REGION]", "[Avg]"),
        ],
    );
    for (role, table, filter) in [
        ("South", "Regions", "Regions[REGION] = \"South\""),
        ("Low", "Orders", "Orders[QTY] <= 5"),
    ] {
        run(&mut s, "role.add", json!({"name": role}));
        let p = json!({"role": role, "table": table, "filter_expression": filter});
        run(&mut s, "role.set_filter", p);
    }
    connect(&mut s, &server);
    aggregate(&mut s, "Agg", 0, &[]);
    let view = |s: &mut Session, role: &str| {
        run(s, "view.interact", json!({"action": "view_as", "roles": [role]}));
    };
    view(&mut s, "South");
    for (name, want) in names.iter().zip([json!([["South", 70]]), json!([["South", 35]])]) {
        let d = data(&s, name);
        assert_eq!(rows(&d), want, "{d}");
        assert_eq!(d["aggregations"]["tables"], json!(["Agg"]), "{d}");
        assert!(d.get("direct_query").is_none(), "{d}");
    }
    let missed = |s: &Session, want: Value| {
        let d = data(s, &names[0]);
        assert_eq!(rows(&d), want, "{d}");
        assert_ne!(d["aggregations"]["hit"], true, "{d}");
        assert!(!d["direct_query"].is_null(), "{d}");
    };
    aggregate(&mut s, "Agg", 0, &["AggRegion"]);
    missed(&s, json!([["South", 70]]));
    aggregate(&mut s, "Agg", 0, &[]);
    view(&mut s, "Low");
    missed(&s, json!([["North", 30], ["South", 30]]));
    run(&mut s, "view.interact", json!({"action": "view_as", "roles": []}));
    let _reader = crate::call_scope::served_roles(Some(crate::call_scope::ServedRoles {
        roles: vec!["South".into()],
        user: "ana@test".into(),
        custom_data: None,
    }));
    let d = data(&s, &names[0]);
    assert_eq!(rows(&d), json!([["South", 70]]), "{d}");
    assert!(
        d.get("aggregations").is_none() && !d.to_string().contains("Agg"),
        "{d}"
    );
}

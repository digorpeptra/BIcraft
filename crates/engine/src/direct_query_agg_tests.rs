//! Aggregations sent to DirectQuery sources (`preview_dq_agg.rs`) over the fake Snowflake
//! account, the fake Databricks warehouse, the fake TDS server, the fake PostgreSQL server and the
//! fake Kusto server (synthetic rows): a visual of grouped sums, counts, minimums, maximums, distinct counts and
//! averages gets the same values from a `GROUP BY` query as from the table's rows, and a visual
//! that needs more reads the rows.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Session;
use crate::refresh::{SnowflakeTokenSource, TestEndpoint, TokenSource};
use crate::tempdir::TempDir;

use crate::refresh::snowflake_tests::fake_snowflake::{Account, FakeServer, FakeTable};

use crate::refresh::tests::fake_databricks;

const HOST: &str = "agg-acct.snowflakecomputing.com";
const TOKEN: &str = "agg-snowflake-pat-0000";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A session whose visuals of one dimension join it at the source (`Settings::joined`).
fn joining() -> Session {
    let mut s = Session::new();
    s.direct_query.joined = true;
    s
}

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

/// The rows `QTY >= 3` keeps.
fn qty_at_least_3() -> Vec<usize> {
    ROWS.iter()
        .enumerate()
        .filter(|(_, r)| r.1.is_some_and(|q| q >= 3))
        .map(|(i, _)| i)
        .collect()
}

fn cells() -> Vec<Vec<Value>> {
    ROWS.iter()
        .map(|(id, qty, region, amount)| {
            vec![
                json!(id.to_string()),
                qty.map_or(Value::Null, |q| json!(q.to_string())),
                json!(region),
                amount.map_or(Value::Null, |a| json!(a)),
            ]
        })
        .collect()
}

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
            ],
            cells(),
        ),
    );
    let mut filtered = HashMap::new();
    filtered.insert("\"QTY\" >= ?|3".to_string(), qty_at_least_3());
    Account {
        token: TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        filtered,
        ..Account::default()
    }
}

const SNOWFLAKE_QUERY: &str = "let\n    Source = Snowflake.Databases(\"agg-acct.snowflakecomputing.com\", \"COMPUTE_WH\", [Implementation = \"2.0\"]),\n    \
     SALES_Database = Source{[Name = \"SALES\", Kind = \"Database\"]}[Data],\n    \
     PUBLIC_Schema = SALES_Database{[Name = \"PUBLIC\", Kind = \"Schema\"]}[Data],\n    \
     ORDERS_Table = PUBLIC_Schema{[Name = \"ORDERS\", Kind = \"Table\"]}[Data]\nin\n    ORDERS_Table";

/// The simple measures `preview_dq_agg.rs` answers from groups, and one it does not.
const MEASURES: &[(&str, &str)] = &[
    ("Rows", "COUNTROWS(Orders)"),
    ("Total", "SUM(Orders[AMOUNT])"),
    ("Avg", "AVERAGE(Orders[AMOUNT])"),
    ("Cnt", "COUNT(Orders[AMOUNT])"),
    ("Lo", "MIN(Orders[QTY])"),
    ("Hi", "MAX('Orders'[AMOUNT])"),
    ("Qtys", "DISTINCTCOUNT(Orders[QTY])"),
    (
        "Share",
        "DIVIDE(SUM(Orders[AMOUNT]), CALCULATE(SUM(Orders[AMOUNT]), ALL(Orders)))",
    ),
    ("Each", "DIVIDE([Total], [Rows]) + 1"),
    ("Mid", "MEDIAN(Orders[QTY])"),
];

/// A session with the DirectQuery table Orders (`query`, columns `names`: ID, QTY, REGION,
/// AMOUNT as the source names them) and a page of `visuals` (fields, optional `QTY >= 3`).
fn session(
    dir: &TempDir,
    query: &str,
    names: [&str; 4],
    visuals: &[(Value, bool)],
) -> (Session, Vec<String>) {
    let mut s = joining();
    run(&mut s, "model.new", json!({"name": "Agg"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
    );
    for ((name, ty), src) in [
        ("ID", "int64"),
        ("QTY", "int64"),
        ("REGION", "string"),
        ("AMOUNT", "double"),
    ]
    .into_iter()
    .zip(names)
    {
        run(
            &mut s,
            "column.add",
            json!({"table": "Orders", "name": name, "data_type": ty, "source_column": src}),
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
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut names = Vec::new();
    for (fields, filtered) in visuals {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        if *filtered {
            run(
                &mut s,
                "visual.filter",
                json!({"page": "Main", "visual": v, "field": "Orders[QTY]", "op": ">=", "value": 3}),
            );
        }
        names.push(v);
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
    (s, names)
}

fn snowflake(s: &mut Session, server: &FakeServer) {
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
}

/// The data of visual `visual` once a snapshot evaluated it.
fn data(s: &Session, visual: &str) -> Value {
    data_of(s, &[visual.to_string()]).remove(0)
}

/// [`data`] of each of `visuals`, from the same snapshot: it holds every visual of the page, so
/// one per visual took a time growing with the square of their number.
fn data_of(s: &Session, visuals: &[String]) -> Vec<Value> {
    let mut found: Vec<Option<Value>> = vec![None; visuals.len()];
    for _ in 0..50 {
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().into_iter().flatten();
        for v in pages.flat_map(|p| p["visuals"].as_array().into_iter().flatten()) {
            for (name, data) in visuals.iter().zip(&mut found) {
                if data.is_none() && v["name"] == **name && !v["data"].is_null() {
                    *data = Some(v["data"].clone());
                }
            }
        }
        if found.iter().all(Option::is_some) {
            return found.into_iter().flatten().collect();
        }
    }
    let missing = visuals.iter().zip(&found).find(|(_, d)| d.is_none());
    panic!("visual {} was not evaluated", missing.unwrap().0)
}

/// Whether two answers hold the same values (numbers within rounding of the last digits).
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

/// The values of an answer: everything but the note of where they came from.
fn values(d: &Value) -> Value {
    let mut d = d.clone();
    if let Some(o) = d.as_object_mut() {
        o.remove("direct_query");
    }
    d
}

fn path(d: &Value) -> &str {
    d["direct_query"]["tables"][0]["path"]
        .as_str()
        .unwrap_or_default()
}

/// Table `Orders` of `query` in DirectQuery (whole-number columns `ID`, `GRP`, `QTY`, measure
/// `Total` the sum of `QTY`) and a table visual of `Orders[GRP]` and `[Total]`: its name.
fn grouped_visual(s: &mut Session, query: &str) -> String {
    run(
        s,
        "table.add",
        json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
    );
    for c in ["ID", "GRP", "QTY"] {
        run(
            s,
            "column.add",
            json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
        );
    }
    run(
        s,
        "measure.add",
        json!({"table": "Orders", "name": "Total", "expression": "SUM(Orders[QTY])"}),
    );
    run(
        s,
        "table.set_storage_mode",
        json!({"table": "Orders", "mode": "directQuery"}),
    );
    run(s, "report.new", json!({}));
    run(s, "page.add", json!({"display_name": "Main"}));
    run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
               "fields": [{"role": "Values", "field": "Orders[GRP]"}, {"role": "Values", "field": "[Total]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Each visual's answer, then the same with the rows read instead (`rows_only`): equal values.
fn compare_paths(s: &mut Session, connector: &str, visuals: &[String]) -> Vec<Value> {
    let grouped = data_of(s, visuals);
    s.direct_query.rows_only = true;
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    for ((v, g), rows) in visuals.iter().zip(&grouped).zip(data_of(s, visuals)) {
        assert_eq!(rows["status"], "ok", "{rows}");
        assert_eq!(path(&rows), "rows", "{rows}");
        assert!(
            same(&values(g), &values(&rows)),
            "{v}:\ngrouped {g}\nrows    {rows}"
        );
    }
    s.direct_query.rows_only = false;
    grouped
}

/// The visuals answered from groups: a table with every simple measure and implicit
/// aggregations (averages and counts too), the same under `QTY >= 3`, totals without any key, and a
/// share of every order, alone and under `QTY >= 3`.
fn grouped_visuals() -> Vec<(Value, bool)> {
    let mut all = vec![
        json!({"role": "Values", "field": "Orders[REGION]"}),
        json!({"role": "Values", "field": "Sum(Orders[AMOUNT])"}),
        json!({"role": "Values", "field": "Max(Orders[ID])"}),
        json!({"role": "Values", "field": "Avg(Orders[AMOUNT])"}),
        json!({"role": "Values", "field": "CountNonNull(Orders[QTY])"}),
    ];
    for (m, _) in MEASURES.iter().filter(|(m, _)| *m != "Mid" && *m != "Share") {
        all.push(json!({"role": "Values", "field": format!("[{m}]")}));
    }
    let totals = json!([{"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Avg]"},
                        {"role": "Values", "field": "[Lo]"}]);
    // it removes filters, so none is sent with it
    let share = json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Share]"},
                       {"role": "Values", "field": "[Each]"}]);
    vec![
        (json!(all.clone()), false),
        (json!(all), true),
        (totals, false),
        (share.clone(), false),
        (share, true),
    ]
}

#[test]
fn snowflake_groups_give_the_values_of_the_rows() {
    let dir = TempDir::new("engine-dq-agg-snowflake");
    let server = FakeServer::start(account());
    let (mut s, visuals) = session(
        &dir,
        SNOWFLAKE_QUERY,
        ["ID", "QTY", "REGION", "AMOUNT"],
        &grouped_visuals(),
    );
    snowflake(&mut s, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    let grouped = compare_paths(&mut s, "snowflake", &visuals);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
        assert!(
            d["direct_query"]["note"].as_str().unwrap().contains("GROUP BY"),
            "{d}"
        );
    }
    // three regions, and East's blank sums stay blank
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 3, "{}", grouped[0]);
    let st = server.statements();
    assert!(
        st.iter().any(
            |q| q.starts_with("SELECT \"REGION\", \"QTY\", SUM(\"AMOUNT\") AS \"bicraft_dq_0\"")
                && q.contains("COUNT(*) AS ")
                && q.ends_with(" GROUP BY \"REGION\", \"QTY\"")
        ),
        "{st:?}"
    );
    assert!(
        st.iter().any(|q| q.contains(" WHERE \"QTY\" >= ? GROUP BY ")),
        "{st:?}"
    );
    assert!(st.iter().any(|q| q.ends_with(" HAVING COUNT(*) > 0")), "{st:?}");
    // the rows each visual would otherwise read were not fetched while grouping
    let whole = "SELECT \"ID\", \"QTY\", \"REGION\", \"AMOUNT\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\"";
    let before_rows = st.iter().position(|q| q == whole);
    let first_group = st.iter().position(|q| q.contains(" GROUP BY ")).unwrap();
    assert!(before_rows.is_none_or(|i| i > first_group), "{st:?}");
}

/// A measure's dynamic format string over a DirectQuery table is read from the groups with the
/// values (G345), and gives the formats the rows give: one that reads the value alone, one that reads
/// a column and another measure, one of a chart without totals; a format that needs the rows' median
/// keeps them.
#[test]
fn dynamic_formats_come_with_the_groups() {
    let dir = TempDir::new("engine-dq-agg-formats");
    let server = FakeServer::start(account());
    let by_region =
        |m: &str| json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": m}]);
    let visuals = vec![
        (by_region("[Total]"), false),
        (by_region("[Total]"), true),
        (by_region("[Rows]"), false),
        (by_region("[Avg]"), false),
        (json!([{"role": "Values", "field": "[Total]"}]), false),
        (by_region("[Cnt]"), false),
    ];
    let (mut s, mut names) = session(&dir, SNOWFLAKE_QUERY, ["ID", "QTY", "REGION", "AMOUNT"], &visuals);
    names.push(
        run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "columnChart", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": [{"role": "Category", "field": "Orders[REGION]"}, {"role": "Y", "field": "[Total]"}]}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    let formats = [
        (
            "Total",
            r##"IF(SELECTEDVALUE(Orders[REGION]) = "North", "0.0 ""N""", IF([Rows] > 2, "#,0 ""many""", BLANK()))"##,
        ),
        ("Rows", r##"IF(SELECTEDMEASURE() > 2, "0 ""rows""", "0")"##),
        (
            "Avg",
            r##"VAR x = SELECTEDMEASURE() - [Total] RETURN IF(ISBLANK([Total]), "0", IF(x < -20, "$#,0", "€#,0"))"##,
        ),
        (
            "Cnt",
            r##"IF(MEDIAN(Orders[QTY]) > 4.6, "0 ""above""", "0 ""under""")"##,
        ),
    ];
    for m in s
        .model
        .as_mut()
        .unwrap()
        .tables
        .iter_mut()
        .flat_map(|t| &mut t.measures)
    {
        if let Some((_, f)) = formats.iter().find(|(n, _)| *n == m.name) {
            m.extra
                .insert("formatStringDefinition".into(), json!({"expression": f}));
        }
    }
    snowflake(&mut s, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    let (median, grouped) = (names.remove(5), names);
    let answers = compare_paths(&mut s, "snowflake", &grouped);
    for d in &answers {
        assert_eq!(path(d), "aggregate", "{d}");
        assert!(
            d["formats_reason"].is_null() && d["formats_done"].is_null(),
            "{d}"
        );
        assert!(!d["formats"]["texts"].as_array().unwrap().is_empty(), "{d}");
    }
    let texts = |d: &Value| d["formats"]["texts"].to_string();
    assert!(texts(&answers[0]).contains("N") && texts(&answers[0]).contains("many"));
    let d = data(&s, &median);
    assert_eq!(path(&d), "rows", "{d}");
    assert!(texts(&d).contains("above") && texts(&d).contains("under"), "{d}");
}

#[test]
fn a_visual_that_needs_more_than_groups_reads_the_rows() {
    let dir = TempDir::new("engine-dq-agg-rows");
    let server = FakeServer::start(account());
    let visuals = vec![
        // a median, which no groups give
        (
            json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Mid]"}]),
            false,
        ),
        // a median as an implicit aggregation (not sent)
        (
            json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "Median(Orders[AMOUNT])"}]),
            false,
        ),
        // a column summed and counted distinct at once
        (
            json!([{"role": "Values", "field": "Sum(Orders[QTY])"}, {"role": "Values", "field": "[Qtys]"}]),
            false,
        ),
    ];
    let (mut s, names) = session(&dir, SNOWFLAKE_QUERY, ["ID", "QTY", "REGION", "AMOUNT"], &visuals);
    snowflake(&mut s, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    for v in &names {
        let d = data(&s, v);
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(&d), "rows", "{d}");
    }
    let st = server.statements();
    assert!(
        st.iter()
            // (but how many rows the table has: too few to count those that are alike)
            .filter(|q| !q.starts_with("SELECT COUNT(*) AS \"n\" FROM "))
            .all(|q| !q.contains("GROUP BY") && !q.contains("HAVING")),
        "{st:?}"
    );
}

#[test]
fn databricks_groups_give_the_values_of_the_rows() {
    use fake_databricks::{FakeServer, FakeTable, Warehouse};
    const DB_HOST: &str = "dbc-agg.cloud.databricks.com";
    const DB_TOKEN: &str = "agg-databricks-token-0000";
    let mut tables = HashMap::new();
    tables.insert(
        "main.sales.orders".to_string(),
        FakeTable::new(
            &[
                ("id", "LONG", "bigint"),
                ("qty", "LONG", "bigint"),
                ("region", "STRING", "string"),
                ("amount", "DECIMAL", "decimal(12,2)"),
            ],
            cells(),
        ),
    );
    let mut filtered = HashMap::new();
    filtered.insert("`qty` >= :p0|3".to_string(), qty_at_least_3());
    let server = FakeServer::start(Warehouse {
        token: DB_TOKEN.into(),
        warehouse_id: "0123abcd".into(),
        tables,
        filtered,
        ..Warehouse::default()
    });
    let query = format!(
        "let\n    Source = DatabricksMultiCloud.Catalogs(\"{DB_HOST}\", \"/sql/1.0/warehouses/0123abcd\", [Catalog = null, Database = null, EnableAutomaticProxyDiscovery = null]),\n    \
         main_Database = Source{{[Name = \"main\", Kind = \"Database\"]}}[Data],\n    \
         sales_Schema = main_Database{{[Name = \"sales\", Kind = \"Schema\"]}}[Data],\n    \
         orders_Table = Table.SelectRows(sales_Schema, each [Name] = \"orders\"){{0}}[Data]\nin\n    orders_Table"
    );
    let dir = TempDir::new("engine-dq-agg-databricks");
    let (mut s, visuals) = session(
        &dir,
        &query,
        ["id", "qty", "region", "amount"],
        &grouped_visuals(),
    );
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
        bicraft_databricks::Token::new(DB_TOKEN).ok_or_else(|| "no token".to_string())
    })));
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["databricks"]}),
    );
    let grouped = compare_paths(&mut s, "databricks", &visuals);
    for d in &grouped {
        assert_eq!(path(d), "aggregate", "{d}");
    }
    let st = server.statements();
    assert!(
        st.iter().any(|q| q.contains(" WHERE `qty` >= :p0 GROUP BY ")),
        "{st:?}"
    );
    assert!(
        st.iter().any(|q| q.contains("SUM(`amount`) AS `bicraft_dq_")),
        "{st:?}"
    );
}

mod sqlserver {
    //! The fake TDS server answers the statements BIcraft writes over one table of whole numbers
    //! (dbo.Orders: ID, GRP, QTY), grouped ones computed from its rows.

    use super::*;
    use bicraft_sqlserver::fake::{self, Script, tok};
    use bicraft_sqlserver::tls;

    const USER: &str = "reader";
    const PASSWORD: &str = "agg-s3cret";

    /// ID, GRP, QTY.
    type Row = (i32, Option<i32>, Option<i32>);
    const T: &[Row] = &[
        (1, Some(1), Some(4)),
        (2, Some(1), None),
        (3, Some(2), Some(7)),
        (4, None, Some(1)),
        (5, Some(2), Some(-2)),
        (6, Some(3), None),
    ];
    const COLS: [&str; 3] = ["ID", "GRP", "QTY"];

    fn cell(r: &Row, c: &str) -> Option<i32> {
        match c {
            "ID" => Some(r.0),
            "GRP" => r.1,
            _ => r.2,
        }
    }

    fn null_or(v: Option<i64>, wide: bool) -> Vec<u8> {
        match (v, wide) {
            (Some(v), true) => tok::bigint(v),
            (Some(v), false) => tok::int(i32::try_from(v).ok()),
            (None, _) => vec![0],
        }
    }

    /// `[name]` → name.
    fn unquote(s: &str) -> String {
        s.trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .replace("]]", "]")
    }

    pub(super) fn answer(q: &str) -> Option<Vec<u8>> {
        if q == bicraft_sqlserver::sql::objects(None) {
            let mut t = tok::columns(&[
                ("name", tok::NVARCHAR),
                ("name", tok::NVARCHAR),
                ("type", tok::NVARCHAR),
            ]);
            t.extend_from_slice(&tok::row(&[
                &tok::nvarchar(Some("dbo")),
                &tok::nvarchar(Some("Orders")),
                &tok::nvarchar(Some("U ")),
            ]));
            return Some(t);
        }
        let rest = q.strip_prefix("SELECT ")?;
        let (items, tail) = rest.split_once(" FROM [dbo].[Orders]")?;
        if items == "TOP (0) *" {
            return Some(tok::columns(&COLS.map(|c| (c, tok::INT))));
        }
        let keys = match tail.split_once(" GROUP BY ") {
            Some(("", k)) => k.split(", ").map(unquote).collect::<Vec<_>>(),
            None if tail == " HAVING COUNT_BIG(*) > 0" => Vec::new(),
            None if tail.is_empty() => {
                // the rows themselves
                let names: Vec<String> = items.split(", ").map(unquote).collect();
                let cols: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), tok::INT)).collect();
                let mut t = tok::columns(&cols);
                for r in T {
                    let vals: Vec<Vec<u8>> = names.iter().map(|n| tok::int(cell(r, n))).collect();
                    let refs: Vec<&[u8]> = vals.iter().map(Vec::as_slice).collect();
                    t.extend_from_slice(&tok::row(&refs));
                }
                return Some(t);
            }
            _ => return None,
        };
        let mut groups: Vec<(Vec<Option<i32>>, Vec<&Row>)> = Vec::new();
        for r in T {
            let k: Vec<Option<i32>> = keys.iter().map(|c| cell(r, c)).collect();
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, m)) => m.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        let mut cols: Vec<(String, &[u8])> = Vec::new();
        let mut out: Vec<Vec<Vec<u8>>> = vec![Vec::new(); groups.len()];
        for item in items.split(", ") {
            let Some((call, alias)) = item.rsplit_once(" AS ") else {
                let c = unquote(item);
                for (row, (_, m)) in out.iter_mut().zip(&groups) {
                    row.push(tok::int(cell(m[0], &c)));
                }
                cols.push((c, tok::INT));
                continue;
            };
            let (f, arg) = call.split_once('(')?;
            let arg = arg.strip_suffix(')')?;
            let wide = f != "MIN" && f != "MAX";
            for (row, (_, m)) in out.iter_mut().zip(&groups) {
                let col = arg
                    .strip_prefix("CAST(")
                    .and_then(|a| a.strip_suffix(" AS bigint)"))
                    .unwrap_or(arg);
                let vals: Vec<i64> = if col == "*" {
                    m.iter().map(|_| 1).collect()
                } else {
                    let c = unquote(col);
                    m.iter().filter_map(|r| cell(r, &c)).map(i64::from).collect()
                };
                let v = match f {
                    "COUNT_BIG" => Some(vals.len() as i64),
                    "SUM" => (!vals.is_empty()).then(|| vals.iter().sum()),
                    "MIN" => vals.iter().copied().min(),
                    "MAX" => vals.iter().copied().max(),
                    _ => return None,
                };
                row.push(null_or(v, wide));
            }
            cols.push((unquote(alias), if wide { tok::BIGINT } else { tok::INT }));
        }
        let names: Vec<(&str, &[u8])> = cols.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        let mut t = tok::columns(&names);
        for row in &out {
            let refs: Vec<&[u8]> = row.iter().map(Vec::as_slice).collect();
            t.extend_from_slice(&tok::row(&refs));
        }
        Some(t)
    }

    #[test]
    fn sql_server_groups_give_the_values_of_the_rows() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = Sql.Database(\"{}\", \"Sales\"),\n    \
             dbo_Orders = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data]\nin\n    dbo_Orders",
            srv.server()
        );
        let dir = TempDir::new("engine-dq-agg-sqlserver");
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.sql_settings = Some(crate::SqlSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::SqlSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
        );
        for c in COLS {
            run(
                &mut s,
                "column.add",
                json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        for (name, expr) in [
            ("Rows", "COUNTROWS(Orders)"),
            ("Total", "SUM(Orders[QTY])"),
            ("Avg", "AVERAGE(Orders[QTY])"),
            ("Cnt", "COUNT(Orders[QTY])"),
            ("Lo", "MIN(Orders[QTY])"),
            ("Ids", "DISTINCTCOUNT(Orders[ID])"),
        ] {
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
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let mut visuals = Vec::new();
        for fields in [
            json!([{"role": "Values", "field": "Orders[GRP]"}, {"role": "Values", "field": "Max(Orders[QTY])"},
                   {"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"},
                   {"role": "Values", "field": "[Avg]"}, {"role": "Values", "field": "[Cnt]"},
                   {"role": "Values", "field": "[Lo]"}, {"role": "Values", "field": "[Ids]"}]),
            json!([{"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"}]),
        ] {
            visuals.push(
                run(
                    &mut s,
                    "visual.add",
                    json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                           "height": 300, "fields": fields}),
                )["visual"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["sqlserver"]}),
        );
        let grouped = compare_paths(&mut s, "sqlserver", &visuals);
        for d in &grouped {
            assert_eq!(path(d), "aggregate", "{d}");
        }
        // the null group, and four groups in all
        assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
        let batches = srv.seen().batches;
        assert!(
            batches
                .iter()
                .any(|q| q.contains("SUM(CAST([QTY] AS bigint)) AS [bicraft_dq_")
                    && q.contains(" GROUP BY [GRP]")),
            "{batches:?}"
        );
        assert!(
            batches.iter().any(|q| q.ends_with(" HAVING COUNT_BIG(*) > 0")),
            "{batches:?}"
        );
        // the password never reaches an answer or a statement
        assert!(batches.iter().all(|q| !q.contains(PASSWORD)));
    }

    /// A grouped visual runs several evaluations against the source (the query's columns,
    /// whether the grouping folds, the grouped query): they share one connection of the
    /// session, so it logs in once, and the next read of the visual reuses it after a
    /// `SELECT 1`.
    #[test]
    fn sql_server_visual_evaluations_log_in_once() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = Sql.Database(\"{}\", \"Sales\"),\n    \
             dbo_Orders = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data]\nin\n    dbo_Orders",
            srv.server()
        );
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.sql_settings = Some(crate::SqlSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::SqlSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        let visual = grouped_visual(&mut s, &query);
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["sqlserver"]}),
        );
        let d = data(&s, &visual);
        assert_eq!(path(&d), "aggregate", "{d}");
        let seen = srv.seen();
        assert!(seen.batches.len() > 1, "{:?}", seen.batches);
        assert_eq!(seen.logins.len(), 1, "{:?}", seen.batches);
        // read again from the source (a new epoch): the idle connection, checked first
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["sqlserver"]}),
        );
        let again = data(&s, &visual);
        assert_eq!(again["rows"], d["rows"]);
        let seen = srv.seen();
        assert!(seen.pings > 0);
        assert_eq!(seen.logins.len(), 1);
    }
}

mod postgres {
    //! The fake PostgreSQL server answers the statements BIcraft writes over one table of whole
    //! numbers (public.orders: ID, GRP, QTY), grouped ones computed from its rows.

    use super::*;
    use bicraft_postgres::fake::{self, Reply, Script};
    use bicraft_postgres::tls;
    use bicraft_postgres::types::oid;

    const USER: &str = "reader";
    const PASSWORD: &str = "agg-pg-s3cret";

    /// ID, GRP, QTY.
    type Row = (i32, Option<i32>, Option<i32>);
    const T: &[Row] = &[
        (1, Some(1), Some(4)),
        (2, Some(1), None),
        (3, Some(2), Some(7)),
        (4, None, Some(1)),
        (5, Some(2), Some(-2)),
        (6, Some(3), None),
    ];
    const COLS: [&str; 3] = ["ID", "GRP", "QTY"];

    fn cell(r: &Row, c: &str) -> Option<i64> {
        match c {
            "ID" => Some(r.0),
            "GRP" => r.1,
            _ => r.2,
        }
        .map(i64::from)
    }

    /// `"name"` → name.
    fn unquote(s: &str) -> String {
        s.trim().trim_matches('"').replace("\"\"", "\"")
    }

    fn rows(cols: &[(String, u32)], out: &[Vec<Option<String>>]) -> Reply {
        let cols: Vec<(&str, u32)> = cols.iter().map(|(n, o)| (n.as_str(), *o)).collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    fn answer(q: &str) -> Reply {
        let refuse = || Reply::Error("42601".into(), format!("the fake does not know `{q}`"));
        if q == bicraft_postgres::sql::OBJECTS {
            return Reply::rows(
                &[
                    ("nspname", oid::NAME),
                    ("relname", oid::NAME),
                    ("relkind", oid::TEXT),
                ],
                &[&[Some("public"), Some("orders"), Some("r")]],
            );
        }
        let Some((items, tail)) = q
            .strip_prefix("SELECT ")
            .and_then(|r| r.split_once(" FROM \"public\".\"orders\""))
        else {
            return refuse();
        };
        if items == "*" && tail == " LIMIT 0" {
            let cols: Vec<(String, u32)> = COLS.iter().map(|c| (c.to_string(), oid::INT4)).collect();
            return rows(&cols, &[]);
        }
        let keys = match tail.split_once(" GROUP BY ") {
            Some(("", k)) => k.split(", ").map(unquote).collect::<Vec<_>>(),
            None if tail == " HAVING COUNT(*) > 0" => Vec::new(),
            None if tail.is_empty() => {
                // the rows themselves
                let names: Vec<String> = items.split(", ").map(unquote).collect();
                let cols: Vec<(String, u32)> = names.iter().map(|n| (n.clone(), oid::INT4)).collect();
                let out: Vec<Vec<Option<String>>> = T
                    .iter()
                    .map(|r| names.iter().map(|n| cell(r, n).map(|v| v.to_string())).collect())
                    .collect();
                return rows(&cols, &out);
            }
            _ => return refuse(),
        };
        let mut groups: Vec<(Vec<Option<i64>>, Vec<&Row>)> = Vec::new();
        for r in T {
            let k: Vec<Option<i64>> = keys.iter().map(|c| cell(r, c)).collect();
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, m)) => m.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        let mut cols: Vec<(String, u32)> = Vec::new();
        let mut out: Vec<Vec<Option<String>>> = vec![Vec::new(); groups.len()];
        for item in items.split(", ") {
            let Some((call, alias)) = item.rsplit_once(" AS ") else {
                let c = unquote(item);
                for (row, (_, m)) in out.iter_mut().zip(&groups) {
                    row.push(cell(m[0], &c).map(|v| v.to_string()));
                }
                cols.push((c, oid::INT4));
                continue;
            };
            let (call, wide) = match call
                .strip_prefix("CAST(")
                .and_then(|c| c.strip_suffix(" AS bigint)"))
            {
                Some(inner) => (inner, true),
                None => (call, call.starts_with("COUNT(")),
            };
            let Some((f, arg)) = call.split_once('(') else {
                return refuse();
            };
            let arg = arg.trim_end_matches(')');
            for (row, (_, m)) in out.iter_mut().zip(&groups) {
                let vals: Vec<i64> = if arg == "*" {
                    m.iter().map(|_| 1).collect()
                } else {
                    let c = unquote(arg);
                    m.iter().filter_map(|r| cell(r, &c)).collect()
                };
                let v = match f {
                    "COUNT" => Some(vals.len() as i64),
                    "SUM" => (!vals.is_empty()).then(|| vals.iter().sum()),
                    "MIN" => vals.iter().copied().min(),
                    "MAX" => vals.iter().copied().max(),
                    _ => return refuse(),
                };
                row.push(v.map(|v| v.to_string()));
            }
            cols.push((unquote(alias), if wide { oid::INT8 } else { oid::INT4 }));
        }
        rows(&cols, &out)
    }

    #[test]
    fn postgresql_groups_give_the_values_of_the_rows() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    \
             public_orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data]\nin\n    public_orders",
            srv.server()
        );
        let dir = TempDir::new("engine-dq-agg-postgres");
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.pg_settings = Some(crate::PgSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::PgSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "postgresql", "server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
        );
        for c in COLS {
            run(
                &mut s,
                "column.add",
                json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        for (name, expr) in [
            ("Rows", "COUNTROWS(Orders)"),
            ("Total", "SUM(Orders[QTY])"),
            ("Avg", "AVERAGE(Orders[QTY])"),
            ("Cnt", "COUNT(Orders[QTY])"),
            ("Lo", "MIN(Orders[QTY])"),
            ("Ids", "DISTINCTCOUNT(Orders[ID])"),
        ] {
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
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let mut visuals = Vec::new();
        for fields in [
            json!([{"role": "Values", "field": "Orders[GRP]"}, {"role": "Values", "field": "Max(Orders[QTY])"},
                   {"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"},
                   {"role": "Values", "field": "[Avg]"}, {"role": "Values", "field": "[Cnt]"},
                   {"role": "Values", "field": "[Lo]"}, {"role": "Values", "field": "[Ids]"}]),
            json!([{"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"}]),
        ] {
            visuals.push(
                run(
                    &mut s,
                    "visual.add",
                    json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                           "height": 300, "fields": fields}),
                )["visual"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let grouped = compare_paths(&mut s, "postgresql", &visuals);
        for d in &grouped {
            assert_eq!(path(d), "aggregate", "{d}");
        }
        // the null group, and four groups in all
        assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
        let queries = srv.seen().prepared;
        assert!(
            queries
                .iter()
                .any(|q| q.contains("CAST(SUM(\"QTY\") AS bigint) AS \"bicraft_dq_")
                    && q.contains(" GROUP BY \"GRP\"")),
            "{queries:?}"
        );
        assert!(
            queries.iter().any(|q| q.ends_with(" HAVING COUNT(*) > 0")),
            "{queries:?}"
        );
        assert!(queries.iter().all(|q| !q.contains(PASSWORD)));
    }

    /// A grouped visual runs several evaluations against the source (the query's columns,
    /// whether the grouping folds, the grouped query): they share one connection of the
    /// session, so it signs in once, and the next visual's refresh reuses it after checking it
    /// still answers (each new connection took about 50 ms of TCP, TLS and sign-in on a local
    /// PostgreSQL 18, 2026-12-08).
    #[test]
    fn postgresql_visual_evaluations_sign_in_once() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    \
             public_orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data]\nin\n    public_orders",
            srv.server()
        );
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.pg_settings = Some(crate::PgSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::PgSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "postgresql", "server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
        );
        for c in COLS {
            run(
                &mut s,
                "column.add",
                json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        run(
            &mut s,
            "measure.add",
            json!({"table": "Orders", "name": "Total", "expression": "SUM(Orders[QTY])"}),
        );
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": "Orders", "mode": "directQuery"}),
        );
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let visual = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": [{"role": "Values", "field": "Orders[GRP]"}, {"role": "Values", "field": "[Total]"}]}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let d = data(&s, &visual);
        assert_eq!(path(&d), "aggregate", "{d}");
        let seen = srv.seen();
        assert!(seen.prepared.len() > 1, "{:?}", seen.prepared);
        assert_eq!(seen.logins.len(), 1, "{:?}", seen.prepared);
        // read again from the source (a new epoch): the idle connection, checked first
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let again = data(&s, &visual);
        assert_eq!(again["rows"], d["rows"]);
        let seen = srv.seen();
        assert!(seen.empty_queries > 0);
        assert_eq!(seen.logins.len(), 1);
    }

    /// G141: a visual whose measure is not sent as a grouping reads the table's rows with only
    /// the columns it may need; a measure that reads a column left out (every column of the
    /// table, through `DISTINCT`) gets the rows of every column instead, with the same values.
    #[test]
    fn postgresql_rows_read_only_the_columns_a_visual_needs() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    \
             public_orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data]\nin\n    public_orders",
            srv.server()
        );
        let dir = TempDir::new("engine-dq-rows-columns-postgres");
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.pg_settings = Some(crate::PgSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::PgSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "postgresql", "server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
        );
        for c in COLS {
            run(
                &mut s,
                "column.add",
                json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        for (name, expr) in [
            // an `ISBLANK` per row is not sent to the source as a grouping (a bare `SUMX` of a
            // column is, and an `IF` of a comparison since 2026-12-09)
            (
                "Iterated",
                "SUMX(Orders, IF(NOT ISBLANK(Orders[QTY]), Orders[QTY]))",
            ),
            ("Distinct rows", "COUNTROWS(DISTINCT(Orders))"),
        ] {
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
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let mut visuals = Vec::new();
        for measure in ["[Iterated]", "[Distinct rows]"] {
            visuals.push(
                run(
                    &mut s,
                    "visual.add",
                    json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                           "height": 300, "fields": [{"role": "Values", "field": "Orders[GRP]"},
                                                     {"role": "Values", "field": measure}]}),
                )["visual"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let narrow = "SELECT \"GRP\", \"QTY\" FROM \"public\".\"orders\"";
        let every = "SELECT \"ID\", \"GRP\", \"QTY\" FROM \"public\".\"orders\"";
        let iterated = data(&s, &visuals[0]);
        assert_eq!(iterated["status"], "ok", "{iterated}");
        assert_eq!(path(&iterated), "rows", "{iterated}");
        let distinct = data(&s, &visuals[1]);
        assert_eq!(distinct["status"], "ok", "{distinct}");
        // the first visual's columns, then the second's (GRP), which was not enough: every column
        let mut sent: Vec<String> = srv
            .seen()
            .prepared
            .into_iter()
            // (nor how many rows the table has)
            .filter(|q| !q.ends_with(" LIMIT 0") && !q.starts_with("SELECT COUNT(*) AS \"n\" FROM "))
            .collect();
        sent.sort();
        let mut want = [narrow, "SELECT \"GRP\" FROM \"public\".\"orders\"", every];
        want.sort_unstable();
        assert_eq!(sent, want, "{sent:?}");
        // the same values as when every column is read from the start
        s.direct_query.every_column = true;
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        for (v, got) in visuals.iter().zip([iterated, distinct]) {
            let whole = data(&s, v);
            assert_eq!(whole["status"], "ok", "{whole}");
            assert!(
                same(&values(&got), &values(&whole)),
                "{v}:\nnarrow {got}\nwhole  {whole}"
            );
        }
    }
}

mod mysql {
    //! The fake MySQL server answers the statements BIcraft writes over one table of whole
    //! numbers (shop.orders: ID, GRP, QTY), grouped ones computed from its rows.

    use super::*;
    use bicraft_mysql::fake::{self, Col, Reply, Script};
    use bicraft_mysql::tls;
    use bicraft_mysql::types::field;

    const USER: &str = "reader";
    const PASSWORD: &str = "agg-my-s3cret";

    /// ID, GRP, QTY.
    type Row = (i32, Option<i32>, Option<i32>);
    const T: &[Row] = &[
        (1, Some(1), Some(4)),
        (2, Some(1), None),
        (3, Some(2), Some(7)),
        (4, None, Some(1)),
        (5, Some(2), Some(-2)),
        (6, Some(3), None),
    ];
    const COLS: [&str; 3] = ["ID", "GRP", "QTY"];

    fn cell(r: &Row, c: &str) -> Option<i64> {
        match c {
            "ID" => Some(r.0),
            "GRP" => r.1,
            _ => r.2,
        }
        .map(i64::from)
    }

    /// `` `name` `` → name.
    fn unquote(s: &str) -> String {
        s.trim().trim_matches('`').replace("``", "`")
    }

    fn rows(cols: &[(String, u8)], out: &[Vec<Option<String>>]) -> Reply {
        let cols: Vec<Col> = cols.iter().map(|(n, t)| Col::new(n, *t)).collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    fn answer(q: &str) -> Reply {
        let refuse = || Reply::error(1064, "42000", &format!("the fake does not know `{q}`"));
        if q == bicraft_mysql::sql::OBJECTS {
            return Reply::rows(
                &[
                    Col::new("TABLE_SCHEMA", field::VAR_STRING),
                    Col::new("TABLE_NAME", field::VAR_STRING),
                    Col::new("TABLE_TYPE", field::VAR_STRING),
                ],
                &[&[Some("shop"), Some("orders"), Some("BASE TABLE")]],
            );
        }
        let Some((items, tail)) = q
            .strip_prefix("SELECT ")
            .and_then(|r| r.split_once(" FROM `shop`.`orders`"))
        else {
            return refuse();
        };
        if items == "*" && tail == " LIMIT 0" {
            let cols: Vec<(String, u8)> = COLS.iter().map(|c| (c.to_string(), field::LONG)).collect();
            return rows(&cols, &[]);
        }
        let keys = match tail.split_once(" GROUP BY ") {
            Some(("", k)) => k.split(", ").map(unquote).collect::<Vec<_>>(),
            None if tail == " HAVING COUNT(*) > 0" => Vec::new(),
            None if tail.is_empty() => {
                // the rows themselves
                let names: Vec<String> = items.split(", ").map(unquote).collect();
                let cols: Vec<(String, u8)> = names.iter().map(|n| (n.clone(), field::LONG)).collect();
                let out: Vec<Vec<Option<String>>> = T
                    .iter()
                    .map(|r| names.iter().map(|n| cell(r, n).map(|v| v.to_string())).collect())
                    .collect();
                return rows(&cols, &out);
            }
            _ => return refuse(),
        };
        let mut groups: Vec<(Vec<Option<i64>>, Vec<&Row>)> = Vec::new();
        for r in T {
            let k: Vec<Option<i64>> = keys.iter().map(|c| cell(r, c)).collect();
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, m)) => m.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        let mut cols: Vec<(String, u8)> = Vec::new();
        let mut out: Vec<Vec<Option<String>>> = vec![Vec::new(); groups.len()];
        for item in items.split(", ") {
            let Some((call, alias)) = item.rsplit_once(" AS ") else {
                let c = unquote(item);
                for (row, (_, m)) in out.iter_mut().zip(&groups) {
                    row.push(cell(m[0], &c).map(|v| v.to_string()));
                }
                cols.push((c, field::LONG));
                continue;
            };
            let (call, wide) = match call
                .strip_prefix("CAST(")
                .and_then(|c| c.strip_suffix(" AS SIGNED)"))
            {
                Some(inner) => (inner, true),
                None => (call, call.starts_with("COUNT(")),
            };
            let Some((f, arg)) = call.split_once('(') else {
                return refuse();
            };
            let arg = arg.trim_end_matches(')');
            for (row, (_, m)) in out.iter_mut().zip(&groups) {
                let vals: Vec<i64> = if arg == "*" {
                    m.iter().map(|_| 1).collect()
                } else {
                    let c = unquote(arg);
                    m.iter().filter_map(|r| cell(r, &c)).collect()
                };
                let v = match f {
                    "COUNT" => Some(vals.len() as i64),
                    "SUM" => (!vals.is_empty()).then(|| vals.iter().sum()),
                    "MIN" => vals.iter().copied().min(),
                    "MAX" => vals.iter().copied().max(),
                    _ => return refuse(),
                };
                row.push(v.map(|v| v.to_string()));
            }
            cols.push((unquote(alias), if wide { field::LONGLONG } else { field::LONG }));
        }
        rows(&cols, &out)
    }

    #[test]
    fn mysql_groups_give_the_values_of_the_rows() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = MySQL.Database(\"{}\", \"shop\"),\n    \
             shop_orders = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data]\nin\n    shop_orders",
            srv.server()
        );
        let dir = TempDir::new("engine-dq-agg-mysql");
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.mysql_settings = Some(crate::MySqlSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::MySqlSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "mysql", "server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
        );
        for c in COLS {
            run(
                &mut s,
                "column.add",
                json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        for (name, expr) in [
            ("Rows", "COUNTROWS(Orders)"),
            ("Total", "SUM(Orders[QTY])"),
            ("Avg", "AVERAGE(Orders[QTY])"),
            ("Cnt", "COUNT(Orders[QTY])"),
            ("Lo", "MIN(Orders[QTY])"),
            ("Ids", "DISTINCTCOUNT(Orders[ID])"),
        ] {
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
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let mut visuals = Vec::new();
        for fields in [
            json!([{"role": "Values", "field": "Orders[GRP]"}, {"role": "Values", "field": "Max(Orders[QTY])"},
                   {"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"},
                   {"role": "Values", "field": "[Avg]"}, {"role": "Values", "field": "[Cnt]"},
                   {"role": "Values", "field": "[Lo]"}, {"role": "Values", "field": "[Ids]"}]),
            json!([{"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"}]),
        ] {
            visuals.push(
                run(
                    &mut s,
                    "visual.add",
                    json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                           "height": 300, "fields": fields}),
                )["visual"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["mysql"]}),
        );
        let grouped = compare_paths(&mut s, "mysql", &visuals);
        for d in &grouped {
            assert_eq!(path(d), "aggregate", "{d}");
        }
        // the null group, and four groups in all
        assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
        let queries = srv.seen().queries;
        assert!(
            queries
                .iter()
                .any(|q| q.contains("CAST(SUM(`QTY`) AS SIGNED) AS `bicraft_dq_")
                    && q.contains(" GROUP BY `GRP`")),
            "{queries:?}"
        );
        assert!(
            queries.iter().any(|q| q.ends_with(" HAVING COUNT(*) > 0")),
            "{queries:?}"
        );
        assert!(queries.iter().all(|q| !q.contains(PASSWORD)));
    }

    /// A grouped visual runs several evaluations against the source (the query's columns,
    /// whether the grouping folds, the grouped query): they share one connection of the
    /// session, so it signs in once, and the next read of the visual reuses it after a
    /// `COM_PING`.
    #[test]
    fn mysql_visual_evaluations_sign_in_once() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = MySQL.Database(\"{}\", \"shop\"),\n    \
             shop_orders = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data]\nin\n    shop_orders",
            srv.server()
        );
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.mysql_settings = Some(crate::MySqlSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::MySqlSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "mysql", "server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        let visual = grouped_visual(&mut s, &query);
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["mysql"]}),
        );
        let d = data(&s, &visual);
        assert_eq!(path(&d), "aggregate", "{d}");
        let seen = srv.seen();
        assert!(seen.queries.len() > 1, "{:?}", seen.queries);
        assert_eq!(seen.logins.len(), 1, "{:?}", seen.queries);
        // read again from the source (a new epoch): the idle connection, checked first
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["mysql"]}),
        );
        let again = data(&s, &visual);
        assert_eq!(again["rows"], d["rows"]);
        let seen = srv.seen();
        assert!(seen.pings > 0);
        assert_eq!(seen.logins.len(), 1);
    }
}

mod kusto {
    //! The fake Kusto server answers the KQL BIcraft writes over one table of whole numbers
    //! (Shop's Orders: ID, GRP, QTY) with a small evaluator of its own: `project`, `take`,
    //! `where <column> > <n>`, and `summarize` with `sum`, `min`, `max`, `count()` and
    //! `countif(isnotnull(…))`, `by` keys (null keys form a group) and, without keys, one row even
    //! for no rows (Kusto's rule). A sum over nulls alone answers 0 here, so a grouped query that
    //! did not turn it back into a blank would differ from the rows.

    use super::*;
    use bicraft_kusto::fake::{self, Reply, Script};

    const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJub25lIn0.agg-kusto-token";

    /// ID, GRP, QTY.
    type Row = (i64, Option<i64>, Option<i64>);
    const T: &[Row] = &[
        (1, Some(1), Some(4)),
        (2, Some(1), None),
        (3, Some(2), Some(7)),
        (4, None, Some(1)),
        (5, Some(2), Some(-2)),
        (6, Some(3), None),
    ];
    const COLS: [&str; 3] = ["ID", "GRP", "QTY"];

    /// `['name']` → name.
    fn unquote(s: &str) -> String {
        let s = s.trim();
        s.strip_prefix("['")
            .and_then(|s| s.strip_suffix("']"))
            .unwrap_or(s)
            .replace("\\'", "'")
    }

    /// `s` split at the `, ` outside parentheses.
    fn items(s: &str) -> Vec<&str> {
        let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0);
        let b = s.as_bytes();
        for (i, c) in b.iter().enumerate() {
            match c {
                b'(' => depth += 1,
                b')' => depth -= 1,
                b',' if depth == 0 && b.get(i + 1) == Some(&b' ') => {
                    out.push(&s[start..i]);
                    start = i + 2;
                }
                _ => {}
            }
        }
        out.push(&s[start..]);
        out
    }

    /// A row of whole numbers.
    type Cells = Vec<Option<i64>>;

    /// A table of named columns of whole numbers.
    struct Tab {
        cols: Vec<String>,
        rows: Vec<Vec<Option<i64>>>,
    }

    impl Tab {
        fn at(&self, r: &[Option<i64>], c: &str) -> Result<Option<i64>, String> {
            let i = self
                .cols
                .iter()
                .position(|n| n == c)
                .ok_or(format!("no column {c}"))?;
            Ok(r[i])
        }

        /// A `project` expression: a column, or `iff(n == 0, long(null), a)`.
        fn expr(&self, r: &[Option<i64>], e: &str) -> Result<Option<i64>, String> {
            if let Some(body) = e.strip_prefix("iff(").and_then(|e| e.strip_suffix(')')) {
                let parts = items(body);
                let [cond, then, other] = parts.as_slice() else {
                    return Err(format!("iff `{e}`"));
                };
                let (n, zero) = cond.split_once(" == ").ok_or("iff condition")?;
                let hit = self.at(r, &unquote(n))? == Some(zero.parse::<i64>().map_err(|e| e.to_string())?);
                return if hit {
                    if *then == "long(null)" {
                        Ok(None)
                    } else {
                        Err(format!("then `{then}`"))
                    }
                } else {
                    self.at(r, &unquote(other))
                };
            }
            self.at(r, &unquote(e))
        }
    }

    fn eval(q: &str) -> Result<Tab, String> {
        let mut ops = q.split("\n| ");
        if ops.next() != Some("['Orders']") {
            return Err("not Orders".into());
        }
        let mut t = Tab {
            cols: COLS.iter().map(|c| c.to_string()).collect(),
            rows: T.iter().map(|r| vec![Some(r.0), r.1, r.2]).collect(),
        };
        for op in ops {
            if let Some(n) = op.strip_prefix("take ") {
                t.rows.truncate(n.parse::<usize>().map_err(|e| e.to_string())?);
            } else if let Some(cond) = op.strip_prefix("where ") {
                let (c, n) = cond.split_once(" > ").ok_or(format!("where `{cond}`"))?;
                let (c, n) = (unquote(c), n.parse::<i64>().map_err(|e| e.to_string())?);
                let mut kept = Vec::new();
                for r in std::mem::take(&mut t.rows) {
                    if t.at(&r, &c)?.is_some_and(|v| v > n) {
                        kept.push(r);
                    }
                }
                t.rows = kept;
            } else if let Some(list) = op.strip_prefix("project ") {
                let mut cols = Vec::new();
                let mut rows = vec![Vec::new(); t.rows.len()];
                for item in items(list) {
                    let (name, e) = item.split_once(" = ").unwrap_or((item, item));
                    for (out, r) in rows.iter_mut().zip(&t.rows) {
                        out.push(t.expr(r, e)?);
                    }
                    cols.push(unquote(name));
                }
                t = Tab { cols, rows };
            } else if let Some(rest) = op.strip_prefix("summarize ") {
                let (aggs, keys) = rest.split_once(" by ").unwrap_or((rest, ""));
                let keys: Vec<String> = if keys.is_empty() {
                    Vec::new()
                } else {
                    items(keys).into_iter().map(unquote).collect()
                };
                let mut groups: Vec<(Cells, Vec<&Cells>)> = Vec::new();
                if keys.is_empty() {
                    groups.push((Vec::new(), t.rows.iter().collect()));
                } else {
                    for r in &t.rows {
                        let k = keys.iter().map(|c| t.at(r, c)).collect::<Result<Vec<_>, _>>()?;
                        match groups.iter_mut().find(|(g, _)| *g == k) {
                            Some((_, m)) => m.push(r),
                            None => groups.push((k, vec![r])),
                        }
                    }
                }
                let mut cols = keys.clone();
                let mut rows: Vec<Vec<Option<i64>>> = groups.iter().map(|(k, _)| k.clone()).collect();
                for item in items(aggs) {
                    let (name, call) = item.split_once(" = ").ok_or(format!("aggregate `{item}`"))?;
                    let (f, arg) = call.split_once('(').ok_or(format!("call `{call}`"))?;
                    let arg = arg.strip_suffix(')').ok_or(format!("call `{call}`"))?;
                    for (out, (_, m)) in rows.iter_mut().zip(&groups) {
                        let vals = |c: &str| -> Result<Vec<i64>, String> {
                            m.iter().filter_map(|r| t.at(r, c).transpose()).collect()
                        };
                        out.push(match f {
                            "count" if arg.is_empty() => Some(m.len() as i64),
                            "countif" => {
                                let c = arg
                                    .strip_prefix("isnotnull(")
                                    .and_then(|a| a.strip_suffix(')'))
                                    .ok_or(format!("countif `{arg}`"))?;
                                Some(vals(&unquote(c))?.len() as i64)
                            }
                            "sum" => Some(vals(&unquote(arg))?.iter().sum()),
                            "min" => vals(&unquote(arg))?.into_iter().min(),
                            "max" => vals(&unquote(arg))?.into_iter().max(),
                            _ => return Err(format!("function `{f}`")),
                        });
                    }
                    cols.push(unquote(name));
                }
                t = Tab { cols, rows };
            } else {
                return Err(format!("operator `{op}`"));
            }
        }
        Ok(t)
    }

    fn answer(db: &str, q: &str, mgmt: bool) -> Reply {
        if mgmt || db != "Shop" {
            return Reply::error("General_BadRequest", &format!("the fake does not know `{q}`"));
        }
        match eval(q) {
            Ok(t) => {
                let cols: Vec<(&str, &str)> = t.cols.iter().map(|c| (c.as_str(), "long")).collect();
                let rows: Vec<Vec<Value>> = t
                    .rows
                    .iter()
                    .map(|r| r.iter().map(|v| v.map_or(Value::Null, |v| json!(v))).collect())
                    .collect();
                Reply::rows(&cols, &rows)
            }
            Err(e) => Reply::error("General_BadRequest", &format!("the fake cannot run `{q}`: {e}")),
        }
    }

    /// DirectQuery's grouped query in KQL (`summarize … by`) gives each visual the values its rows
    /// give: groups with a null key, sums over blanks alone, counts, minimums, averages, distinct
    /// counts, and totals without keys.
    #[test]
    fn kusto_groups_give_the_values_of_the_rows() {
        let srv = fake::start(Script::new(TOKEN, Arc::new(answer))).unwrap();
        let cluster = srv.cluster();
        let query = format!(
            "let\n    Source = AzureDataExplorer.Contents(\"https://{cluster}\", \"Shop\"),\n    \
             Orders_Table = Source{{[Name=\"Orders\"]}}[Data]\nin\n    Orders_Table"
        );
        let dir = TempDir::new("engine-dq-agg-kusto");
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Agg"}));
        s.kusto_settings = Some(crate::KustoSettings {
            encrypt: false,
            ..crate::KustoSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "kusto", "server": cluster, "token": TOKEN}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query}}),
        );
        for c in COLS {
            run(
                &mut s,
                "column.add",
                json!({"table": "Orders", "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        for (name, expr) in [
            ("Rows", "COUNTROWS(Orders)"),
            ("Total", "SUM(Orders[QTY])"),
            ("Avg", "AVERAGE(Orders[QTY])"),
            ("Cnt", "COUNT(Orders[QTY])"),
            ("Lo", "MIN(Orders[QTY])"),
            ("Ids", "DISTINCTCOUNT(Orders[ID])"),
        ] {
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
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let mut visuals = Vec::new();
        for fields in [
            json!([{"role": "Values", "field": "Orders[GRP]"}, {"role": "Values", "field": "Max(Orders[QTY])"},
                   {"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"},
                   {"role": "Values", "field": "[Avg]"}, {"role": "Values", "field": "[Cnt]"},
                   {"role": "Values", "field": "[Lo]"}, {"role": "Values", "field": "[Ids]"}]),
            json!([{"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Total]"}]),
        ] {
            visuals.push(
                run(
                    &mut s,
                    "visual.add",
                    json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                           "height": 300, "fields": fields}),
                )["visual"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["kusto"]}),
        );
        let grouped = compare_paths(&mut s, "kusto", &visuals);
        for d in &grouped {
            assert_eq!(path(d), "aggregate", "{d}");
        }
        // the null group, and four groups in all; group 3's sum is blank (QTY is blank there)
        assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
        let queries = srv.seen().queries();
        assert!(
            queries
                .iter()
                .any(|q| q.contains("\n| summarize ") && q.contains(" by ['GRP']")),
            "{queries:?}"
        );
        assert!(
            queries
                .iter()
                .any(|q| q.contains("\n| where ['bicraft_kusto_rows'] > 0\n| project ")),
            "{queries:?}"
        );
        assert!(srv.seen().requests.iter().all(|r| r.authorized));
    }
}

/// A Snowflake query of table `table` of SALES.PUBLIC (one connection for every table).
fn snowflake_query(table: &str) -> String {
    SNOWFLAKE_QUERY.replace("ORDERS", table)
}

/// A DirectQuery table of the fake account: name, Snowflake table, columns (name, data type).
type SnowTable<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

/// A session of DirectQuery `tables` over the fake account, with `measures` (table, name,
/// expression) and `relationships` (from, to), allowed to query Snowflake, and a page of `visuals` (fields, filters as
/// `visual.filter` params without page and visual).
fn snowflake_session(
    dir: &TempDir,
    server: &FakeServer,
    tables: &[SnowTable<'_>],
    measures: &[(&str, &str, &str)],
    relationships: &[(&str, &str)],
    visuals: &[(Value, Vec<Value>)],
) -> (Session, Vec<String>) {
    let mut s = joining();
    run(&mut s, "model.new", json!({"name": "Agg"}));
    for (name, remote, columns) in tables {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": snowflake_query(remote)}}),
        );
        for (c, ty) in *columns {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
            );
        }
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": name, "mode": "directQuery"}),
        );
    }
    for (t, name, expr) in measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": t, "name": name, "expression": expr}),
        );
    }
    // before the session may read the tables, so no uniqueness is checked
    for (from, to) in relationships {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut names = Vec::new();
    for (fields, filters) in visuals {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        for f in filters {
            let mut p = f.clone();
            p["page"] = json!("Main");
            p["visual"] = json!(v);
            run(&mut s, "visual.filter", p);
        }
        names.push(v);
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Agg"}));
    snowflake(&mut s, server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    (s, names)
}

/// 2024-01-`d` as Snowflake sends a date: days since 1970-01-01.
fn jan_2024(d: i64) -> Value {
    json!((19722 + d).to_string())
}

/// One row of [`filter_rows`]: ID, QTY, REGION, AMOUNT, day of January 2024.
type FilterRow = (
    i64,
    Option<i64>,
    Option<&'static str>,
    Option<&'static str>,
    Option<i64>,
);

/// Regions equal but for case, with quotes, an injection attempt, unicode, M's escape syntax,
/// a blank.
const FILTER_ROWS: &[FilterRow] = &[
    (1, Some(1), Some("North"), Some("10.00"), Some(1)),
    (2, Some(5), Some("north"), Some("20.00"), Some(2)),
    (3, Some(2), Some("O'Hara \"q\""), Some("30.00"), Some(2)),
    (4, Some(7), Some("x' OR 1=1 --"), Some("40.00"), Some(3)),
    (5, None, Some("Zürich😀"), None, Some(3)),
    (6, Some(3), None, Some("7.00"), None),
    (7, Some(4), Some("a#(lf)b"), Some("1.50"), Some(4)),
    (8, Some(5), Some("North"), Some("2.00"), Some(4)),
];

fn filter_rows() -> Vec<Vec<Value>> {
    FILTER_ROWS
        .iter()
        .map(|(id, qty, region, amount, day)| {
            vec![
                json!(id.to_string()),
                qty.map_or(Value::Null, |q| json!(q.to_string())),
                region.map_or(Value::Null, |r| json!(r)),
                amount.map_or(Value::Null, |a| json!(a)),
                day.map_or(Value::Null, jan_2024),
            ]
        })
        .collect()
}

#[test]
fn text_list_and_date_filters_go_to_the_source_bound_and_give_the_values_of_the_rows() {
    let mut tables = HashMap::new();
    tables.insert(
        "SALES.PUBLIC.ORDERS".to_string(),
        FakeTable::new(
            &[
                ("ID", "fixed", Some(18), Some(0)),
                ("QTY", "fixed", Some(18), Some(0)),
                ("REGION", "text", None, None),
                ("AMOUNT", "fixed", Some(12), Some(2)),
                ("DAY", "date", None, None),
            ],
            filter_rows(),
        ),
    );
    // the conditions BIcraft sends, answered as the source would
    let mut filtered = HashMap::new();
    for (key, rows) in [
        ("\"REGION\" IN (?, ?)|North|north", vec![0, 1, 7]),
        ("\"REGION\" IN (?)|x' OR 1=1 --", vec![3]),
        ("\"REGION\" IN (?)|O'Hara \"q\"", vec![2]),
        ("\"REGION\" IN (?)|a#(lf)b", vec![6]),
        ("\"QTY\" IN (?, ?)|1|5", vec![0, 1, 7]),
        ("\"DAY\" >= TO_DATE(?, 'YYYY-MM-DD')|2024-01-03", vec![3, 4, 6, 7]),
    ] {
        filtered.insert(key.to_string(), rows);
    }
    let server = FakeServer::start(Account {
        token: TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        filtered,
        ..Account::default()
    });
    let fields = json!([{"role": "Values", "field": "Orders[REGION]"},
                        {"role": "Values", "field": "Sum(Orders[AMOUNT])"},
                        {"role": "Values", "field": "Avg(Orders[QTY])"},
                        {"role": "Values", "field": "CountNonNull(Orders[AMOUNT])"},
                        {"role": "Values", "field": "[Rows]"}]);
    let filters = [
        json!({"field": "Orders[REGION]", "op": "=", "value": "NORTH"}),
        json!({"field": "Orders[REGION]", "op": "starts_with", "value": "X'"}),
        json!({"field": "Orders[REGION]", "in": ["O'Hara \"q\""]}),
        json!({"field": "Orders[REGION]", "op": "=", "value": "a#(lf)b"}),
        json!({"field": "Orders[QTY]", "in": [1, 5]}),
        json!({"field": "Orders[DAY]", "op": ">=", "value": "2024-01-03"}),
    ];
    let visuals: Vec<(Value, Vec<Value>)> = filters
        .iter()
        .map(|f| (fields.clone(), vec![f.clone()]))
        .collect();
    let dir = TempDir::new("engine-dq-agg-filters");
    let (mut s, names) = snowflake_session(
        &dir,
        &server,
        &[(
            "Orders",
            "ORDERS",
            &[
                ("ID", "int64"),
                ("QTY", "int64"),
                ("REGION", "string"),
                ("AMOUNT", "double"),
                ("DAY", "dateTime"),
            ],
        )],
        &[("Orders", "Rows", "COUNTROWS(Orders)")],
        &[],
        &visuals,
    );
    let grouped = compare_paths(&mut s, "snowflake", &names);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
    }
    let counts: Vec<usize> = grouped
        .iter()
        .map(|d| d["rows"].as_array().map_or(0, Vec::len))
        .collect();
    // North in both cases is one region; four regions from 2024-01-03 on
    assert_eq!(counts, [1, 1, 1, 1, 1, 4], "{grouped:?}");
    let st = server.statements();
    for clause in [
        "\"REGION\" IN (?, ?)",
        "\"REGION\" IN (?)",
        "\"QTY\" IN (?, ?)",
        "\"DAY\" >= TO_DATE(?, 'YYYY-MM-DD')",
    ] {
        assert!(
            st.iter()
                .any(|q| q.contains(&format!(" WHERE {clause} GROUP BY "))),
            "{clause}: {st:?}"
        );
    }
    // texts are bound, never written into a statement
    assert!(
        st.iter()
            .all(|q| !q.contains("1=1") && !q.contains("Hara") && !q.contains("(lf)")),
        "{st:?}"
    );
}

/// Orders (fact) and Customers (dimension) of one account: an order of no customer, one of a
/// customer the table does not hold, a customer row without key.
fn join_account() -> Account {
    let mut tables = HashMap::new();
    let orders: [(i64, Option<i64>, &str); 7] = [
        (1, Some(10), "5.00"),
        (2, Some(10), "7.00"),
        (3, Some(20), "1.00"),
        (4, Some(30), "2.50"),
        (5, None, "4.00"),
        (6, Some(99), "8.00"),
        (7, Some(20), "3.00"),
    ];
    tables.insert(
        "SALES.PUBLIC.ORDERS".to_string(),
        FakeTable::new(
            &[
                ("ID", "fixed", Some(18), Some(0)),
                ("CUST", "fixed", Some(18), Some(0)),
                ("AMOUNT", "fixed", Some(12), Some(2)),
            ],
            orders
                .iter()
                .map(|(id, c, a)| {
                    vec![
                        json!(id.to_string()),
                        c.map_or(Value::Null, |c| json!(c.to_string())),
                        json!(a),
                    ]
                })
                .collect(),
        ),
    );
    let customers: [(Option<i64>, &str, &str); 4] = [
        (Some(10), "Ann", "West"),
        (Some(20), "Bob", "East"),
        (Some(30), "Cy", "West"),
        (None, "Nobody", "West"),
    ];
    tables.insert(
        "SALES.PUBLIC.CUSTOMERS".to_string(),
        FakeTable::new(
            &[
                ("CID", "fixed", Some(18), Some(0)),
                ("CNAME", "text", None, None),
                ("REGION", "text", None, None),
            ],
            customers
                .iter()
                .map(|(c, n, r)| {
                    vec![
                        c.map_or(Value::Null, |c| json!(c.to_string())),
                        json!(n),
                        json!(r),
                    ]
                })
                .collect(),
        ),
    );
    let mut filtered = HashMap::new();
    filtered.insert("\"REGION\" IN (?)|West".to_string(), vec![0, 2, 3]);
    filtered.insert(
        "(\"CID\" IS NOT NULL AND \"REGION\" IN (?))|West".to_string(),
        vec![0, 2],
    );
    Account {
        token: TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        filtered,
        ..Account::default()
    }
}

/// Visuals over Orders and Customers: by region, by customer under a region filter, a total
/// under a region filter.
fn join_visuals() -> Vec<(Value, Vec<Value>)> {
    let west = json!({"field": "Customers[REGION]", "in": ["West"]});
    vec![
        (
            json!([{"role": "Values", "field": "Customers[REGION]"}, {"role": "Values", "field": "Sum(Orders[AMOUNT])"},
                   {"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "Avg(Orders[AMOUNT])"}]),
            Vec::new(),
        ),
        (
            json!([{"role": "Values", "field": "Customers[CNAME]"}, {"role": "Values", "field": "[Total]"}]),
            vec![west.clone()],
        ),
        (json!([{"role": "Values", "field": "[Total]"}]), vec![west]),
    ]
}

/// Orders and Customers related many-to-one on Orders[CUST] → Customers[CID].
fn join_session(dir: &TempDir, server: &FakeServer) -> (Session, Vec<String>) {
    let (s, names) = snowflake_session(
        dir,
        server,
        &[
            (
                "Orders",
                "ORDERS",
                &[("ID", "int64"), ("CUST", "int64"), ("AMOUNT", "double")],
            ),
            (
                "Customers",
                "CUSTOMERS",
                &[("CID", "int64"), ("CNAME", "string"), ("REGION", "string")],
            ),
        ],
        &[
            ("Orders", "Rows", "COUNTROWS(Orders)"),
            ("Orders", "Total", "SUM(Orders[AMOUNT])"),
        ],
        &[("Orders[CUST]", "Customers[CID]")],
        &join_visuals(),
    );
    (s, names)
}

#[test]
fn visuals_over_a_dimension_of_the_same_source_send_one_joined_query() {
    let dir = TempDir::new("engine-dq-agg-join");
    let server = FakeServer::start(join_account());
    let (mut s, names) = join_session(&dir, &server);
    let grouped = compare_paths(&mut s, "snowflake", &names);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
    }
    // West, East and the blank region of the orders of no known customer
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 3, "{}", grouped[0]);
    let st = server.statements();
    assert!(
        st.iter().any(|q| q.contains(
            " LEFT JOIN (SELECT \"CID\" AS \"bicraft_join0_key0\", \
             \"REGION\" AS \"bicraft_dq_d0_0\" FROM \"SALES\".\"PUBLIC\".\"CUSTOMERS\" WHERE \"CID\" IS NOT NULL) \
             AS \"bicraft_join0\" ON \"CUST\" = \"bicraft_join0_key0\""
        ) && q.ends_with(" GROUP BY \"bicraft_dq_d0_0\"")),
        "{st:?}"
    );
    // the dimension's key was checked unique at the source first
    assert!(
        st.iter().any(|q| q
            .contains("FROM \"SALES\".\"PUBLIC\".\"CUSTOMERS\" WHERE \"CID\" IS NOT NULL GROUP BY \"CID\"")),
        "{st:?}"
    );
    // the dimension's filter goes into the joined select, bound
    assert!(
        st.iter()
            .any(|q| q.contains(" WHERE (\"CID\" IS NOT NULL AND \"REGION\" IN (?))) AS \"bicraft_join0\"")),
        "{st:?}"
    );
}

/// A relationship filtering both ways is joined at the source, filtered on the dimension or not,
/// with the values the rows give ([`compare_paths`]).
#[test]
fn a_dimension_related_both_ways_is_joined_with_the_rows_values() {
    let dir = TempDir::new("engine-dq-agg-both");
    let server = FakeServer::start(join_account());
    let (mut s, names) = join_session(&dir, &server);
    run(
        &mut s,
        "relationship.set",
        json!({"from": "Orders[CUST]", "to": "Customers[CID]", "cross_filter": "both"}),
    );
    for d in compare_paths(&mut s, "snowflake", &names) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(&d), "aggregate", "{d}");
    }
}

mod sqlserver_text {
    //! Text keys on SQL Server: the fake TDS server holds dbo.Names (ID, NAME) whose NAME is
    //! `nvarchar` of a binary collation (BIN2: compared exactly but for trailing spaces, which it
    //! groups the way the fake does) or of a case-insensitive one, grouped under its binary twin
    //! (`COLLATE Latin1_General_100_BIN2`) the same way; the fake groups nothing else.

    use super::*;
    use bicraft_sqlserver::fake::{self, Script, tok};
    use bicraft_sqlserver::tls;

    const USER: &str = "reader";
    const PASSWORD: &str = "text-s3cret";

    /// `nvarchar(100)` of Latin1_General_100_BIN2 (LCID 0x0409, the fBinary2 flag, sort id 0).
    const BIN2: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0x00, 0x02, 0x00];

    /// Names equal but for case or trailing spaces, and a blank.
    const NAMES: &[(i32, Option<&str>)] = &[
        (1, Some("Ann")),
        (2, Some("Ann ")),
        (3, Some("ann")),
        (4, Some("Bob")),
        (5, None),
        (6, Some("Bob  ")),
        (7, Some("O'Hara")),
    ];

    fn answer(text: &'static [u8], q: &str) -> Option<Vec<u8>> {
        if q == bicraft_sqlserver::sql::objects(None) {
            let mut t = tok::columns(&[
                ("name", tok::NVARCHAR),
                ("name", tok::NVARCHAR),
                ("type", tok::NVARCHAR),
            ]);
            t.extend_from_slice(&tok::row(&[
                &tok::nvarchar(Some("dbo")),
                &tok::nvarchar(Some("Names")),
                &tok::nvarchar(Some("U ")),
            ]));
            return Some(t);
        }
        let rest = q.strip_prefix("SELECT ")?;
        let (items, tail) = rest.split_once(" FROM [dbo].[Names]")?;
        let ty = |c: &str| if c == "[NAME]" { text } else { tok::INT };
        let cell = |r: &(i32, Option<&str>), c: &str| match c {
            "[NAME]" => tok::nvarchar(r.1),
            _ => tok::int(Some(r.0)),
        };
        if items == "TOP (0) *" {
            return Some(tok::columns(&[("ID", tok::INT), ("NAME", text)]));
        }
        if tail.is_empty() {
            let names: Vec<&str> = items.split(", ").collect();
            let cols: Vec<(&str, &[u8])> = names
                .iter()
                .map(|n| (n.trim_matches(|c| c == '[' || c == ']'), ty(n)))
                .collect();
            let mut t = tok::columns(&cols);
            for r in NAMES {
                let vals: Vec<Vec<u8>> = names.iter().map(|n| cell(r, n)).collect();
                let refs: Vec<&[u8]> = vals.iter().map(Vec::as_slice).collect();
                t.extend_from_slice(&tok::row(&refs));
            }
            return Some(t);
        }
        // `[NAME], COUNT_BIG(*) AS [alias] … GROUP BY [NAME]` on a binary collation, or the key
        // under the binary twin on a case-insensitive one: trailing spaces do not count
        let (key, count) = items.split_once(", ")?;
        let alias = count.strip_prefix("COUNT_BIG(*) AS [")?.strip_suffix(']')?;
        let grouped = if text == BIN2 {
            key == "[NAME]" && tail == " GROUP BY [NAME]"
        } else {
            key == "[NAME] COLLATE Latin1_General_100_BIN2 AS [NAME]"
                && tail == " GROUP BY [NAME] COLLATE Latin1_General_100_BIN2"
        };
        if !grouped {
            return None;
        }
        let mut groups: Vec<(Option<&str>, i64)> = Vec::new();
        for r in NAMES {
            let k = r.1.map(|s| s.trim_end_matches(' '));
            match groups
                .iter_mut()
                .find(|(g, _)| g.map(|s| s.trim_end_matches(' ')) == k)
            {
                Some((_, n)) => *n += 1,
                None => groups.push((r.1, 1)),
            }
        }
        let mut t = tok::columns(&[("NAME", text), (alias, tok::BIGINT)]);
        for (g, n) in groups {
            t.extend_from_slice(&tok::row(&[&tok::nvarchar(g), &tok::bigint(n)]));
        }
        Some(t)
    }

    /// A session over dbo.Names whose NAME has the collation of `text`, with a visual of the
    /// rows by name; the server's batches and the visual's answer.
    fn names_visual(text: &'static [u8], dir: &str) -> (Vec<String>, Value, Option<Value>) {
        let srv = fake::start(Script::new(
            USER,
            PASSWORD,
            Arc::new(move |q: &str| answer(text, q)),
        ))
        .unwrap();
        let query = format!(
            "let\n    Source = Sql.Database(\"{}\", \"Sales\"),\n    \
             dbo_Names = Source{{[Schema=\"dbo\",Item=\"Names\"]}}[Data]\nin\n    dbo_Names",
            srv.server()
        );
        let dir = TempDir::new(dir);
        let mut s = joining();
        run(&mut s, "model.new", json!({"name": "Text"}));
        s.sql_settings = Some(crate::SqlSettings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..crate::SqlSettings::default()
        });
        run(
            &mut s,
            "source.credentials",
            json!({"server": srv.server(), "user": USER, "password": PASSWORD}),
        );
        run(
            &mut s,
            "table.add",
            json!({"name": "Names", "partition": {"source_type": "m", "expression": query}}),
        );
        for (c, ty) in [("ID", "int64"), ("NAME", "string")] {
            run(
                &mut s,
                "column.add",
                json!({"table": "Names", "name": c, "data_type": ty, "source_column": c}),
            );
        }
        run(
            &mut s,
            "measure.add",
            json!({"table": "Names", "name": "Rows", "expression": "COUNTROWS(Names)"}),
        );
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": "Names", "mode": "directQuery"}),
        );
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": [{"role": "Values", "field": "Names[NAME]"}, {"role": "Values", "field": "[Rows]"}]}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Text"}));
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["sqlserver"]}),
        );
        let first = data(&s, &v);
        let rows = (path(&first) == "aggregate").then(|| compare_paths(&mut s, "sqlserver", &[v]).remove(0));
        (srv.seen().batches, first, rows)
    }

    #[test]
    fn text_keys_of_a_binary_collation_are_grouped_at_the_source() {
        let (batches, d, compared) = names_visual(BIN2, "engine-dq-agg-sql-bin2");
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(&d), "aggregate", "{d}");
        assert!(compared.is_some());
        // Ann (any case, any trailing spaces), Bob, O'Hara and the blank name
        assert_eq!(d["rows"].as_array().unwrap().len(), 4, "{d}");
        assert!(
            batches.iter().any(|q| q.ends_with(" GROUP BY [NAME]")),
            "{batches:?}"
        );
    }

    /// A `CI_AS` column groups case variants as one: its keys are grouped under the binary twin,
    /// so each variant comes apart and the model merges them as it stores them.
    #[test]
    fn text_keys_of_a_case_insensitive_collation_are_grouped_under_its_binary_twin() {
        let (batches, d, compared) = names_visual(tok::NVARCHAR, "engine-dq-agg-sql-ci");
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(&d), "aggregate", "{d}");
        assert!(compared.is_some());
        assert_eq!(d["rows"].as_array().unwrap().len(), 4, "{d}");
        assert!(
            batches
                .iter()
                .any(|q| q.ends_with(" GROUP BY [NAME] COLLATE Latin1_General_100_BIN2")),
            "{batches:?}"
        );
    }
}

#[test]
fn a_dual_dimension_is_joined_at_the_source_with_its_fact() {
    let dir = TempDir::new("engine-dq-agg-dual");
    let server = FakeServer::start(join_account());
    let (mut s, names) = join_session(&dir, &server);
    run(
        &mut s,
        "table.set_storage_mode",
        json!({"table": "Customers", "mode": "dual"}),
    );
    // the rows path reads the dimension's imported rows
    run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["snowflake"]}),
    );
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    let grouped = compare_paths(&mut s, "snowflake", &names);
    for d in &grouped {
        assert_eq!(path(d), "aggregate", "{d}");
    }
    let st = server.statements();
    assert!(
        st.iter()
            .any(|q| q.contains(" LEFT JOIN (SELECT \"CID\" AS \"bicraft_join0_key0\"")),
        "{st:?}"
    );
}

#[test]
fn a_dimension_with_duplicate_keys_gives_the_values_of_the_rows() {
    let dir = TempDir::new("engine-dq-agg-dupkeys");
    let mut acct = join_account();
    // customer 20 twice: a join would count its orders twice
    if let Some(t) = acct.tables.get_mut("SALES.PUBLIC.CUSTOMERS") {
        t.rows.push(vec![json!("20"), json!("Bo2"), json!("West")]);
    }
    let server = FakeServer::start(acct);
    let (mut s, names) = join_session(&dir, &server);
    let grouped = compare_paths(&mut s, "snowflake", &names);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
    }
    let st = server.statements();
    assert!(
        st.iter()
            .all(|q| !(q.contains(" LEFT JOIN ") && q.contains(" GROUP BY \"bicraft_dq_d0_key\""))),
        "{st:?}"
    );
}

#[path = "direct_query_iter_tests.rs"]
mod iter_tests;

#[path = "direct_query_fold_tests.rs"]
pub(crate) mod fold_tests;

#[path = "direct_query_live_tests.rs"]
mod live_tests;

#[path = "direct_query_pages_tests.rs"]
mod pages_tests;

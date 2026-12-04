//! `model.lineage` (`lineage.rs`): a measure, a column or a visual's field followed back through
//! DAX, relationships and the Power Query steps to the source, bounded and cycle-safe.

use bicraft_model::{Column, Measure, NamedExpression, Partition, Relationship, SemanticModel, Table};
use bicraft_report::{FieldBinding, FieldRef, Page, Report, Visual};
use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, params: Value) -> Value {
    s.execute("model.lineage", &params)
        .unwrap_or_else(|e| panic!("model.lineage {params}: {e}"))
}

fn m_part(m: &str) -> Partition {
    Partition {
        name: "p".into(),
        source_type: "m".into(),
        expression: Some(m.into()),
        ..Default::default()
    }
}

fn col(name: &str, expression: Option<&str>) -> Column {
    Column {
        name: name.into(),
        expression: expression.map(str::to_string),
        source_column: expression.is_none().then(|| name.to_string()),
        ..Default::default()
    }
}

fn measure(name: &str, e: &str) -> Measure {
    Measure {
        name: name.into(),
        expression: e.into(),
        ..Default::default()
    }
}

/// Sales (a CSV whose `amt` column is renamed `Amount`, a calculated `Net` over it), Product
/// (read through a shared query `Raw Products`), Sales[ProductKey] → Product[ProductKey], and
/// two measures that read each other.
fn session() -> Session {
    let sales_m = "let\n    Source = Csv.Document(File.Contents(\"C:\\data\\sales.csv\"), [Delimiter=\",\"]),\n    \
                   Promoted = Table.PromoteHeaders(Source),\n    \
                   Typed = Table.TransformColumnTypes(Promoted, {{\"amt\", type number}, {\"pk\", Int64.Type}}),\n    \
                   Renamed = Table.RenameColumns(Typed, {{\"amt\", \"Amount\"}, {\"pk\", \"ProductKey\"}})\nin\n    Renamed";
    let model = SemanticModel {
        name: "Shop".into(),
        tables: vec![
            Table {
                name: "Sales".into(),
                columns: vec![
                    col("Amount", None),
                    col("ProductKey", None),
                    col("Net", Some("Sales[Amount] * 0.9")),
                ],
                measures: vec![
                    measure("Total Net", "SUM(Sales[Net])"),
                    measure("Revenue", "SUMX(Sales, Sales[Net] * RELATED(Product[Price]))"),
                    measure("A", "[B] + 1"),
                    measure("B", "[A] + 1"),
                ],
                partitions: vec![m_part(sales_m)],
                ..Default::default()
            },
            Table {
                name: "Product".into(),
                columns: vec![col("ProductKey", None), col("Price", None)],
                partitions: vec![m_part("let\n    Source = #\"Raw Products\"\nin\n    Source")],
                ..Default::default()
            },
        ],
        relationships: vec![Relationship {
            name: "r1".into(),
            from_table: "Sales".into(),
            from_column: "ProductKey".into(),
            to_table: "Product".into(),
            to_column: "ProductKey".into(),
            is_active: true,
            ..Default::default()
        }],
        expressions: vec![NamedExpression {
            name: "Raw Products".into(),
            kind: "m".into(),
            expression: "let\n    Source = #table({\"ProductKey\", \"Price\"}, {{1, 2.5}})\nin\n    Source"
                .into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut s = Session::new();
    s.model = Some(model);
    s.report = Some(Report {
        pages: vec![Page {
            name: "p1".into(),
            display_name: "Page 1".into(),
            visuals: vec![Visual {
                name: "v1".into(),
                fields: vec![FieldBinding {
                    role: "Values".into(),
                    field: FieldRef::Measure {
                        table: "Sales".into(),
                        measure: "Revenue".into(),
                    },
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    s
}

/// Every node of the tree, depth first.
fn nodes(v: &Value) -> Vec<&Value> {
    let mut out = vec![v];
    for c in v["children"].as_array().into_iter().flatten() {
        out.extend(nodes(c));
    }
    out
}

fn find(v: &Value, f: impl Fn(&Value) -> bool) -> &Value {
    nodes(v)
        .into_iter()
        .find(|n| f(n))
        .unwrap_or_else(|| panic!("not found in {v:#}"))
}

#[test]
fn a_measure_goes_back_through_a_calculated_column_and_a_renamed_csv_column_to_the_file() {
    let mut s = session();
    let v = run(&mut s, json!({"field": "[Total Net]"}));
    let tree = &v["tree"];
    assert_eq!(tree["kind"], "measure");
    let net = find(tree, |n| n["kind"] == "column" && n["name"] == "Net");
    assert_eq!(net["calculated"], true);
    let amount = find(net, |n| n["kind"] == "column" && n["name"] == "Amount");
    let q = find(amount, |n| n["kind"] == "query_column");
    assert_eq!((&q["query"], &q["column"]), (&json!("Sales"), &json!("Amount")));
    let renamed = q["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["action"] == "renamed")
        .unwrap_or_else(|| panic!("{q:#}"));
    assert_eq!(
        (&renamed["from"], &renamed["to"]),
        (&json!("amt"), &json!("Amount"))
    );
    let src = find(q, |n| n["kind"] == "source");
    assert_eq!(src["column"], "amt");
    let label = src["sources"][0]["label"].as_str().unwrap_or_default();
    assert!(label.contains("sales.csv"), "{src:#}");
}

#[test]
fn related_adds_the_relationship_it_crosses_and_follows_the_other_tables_query() {
    let mut s = session();
    // through the visual's field
    let v = run(&mut s, json!({"page": "Page 1", "visual": "v1"}));
    let tree = &v["tree"];
    assert_eq!(tree["kind"], "visual");
    let rev = find(tree, |n| n["kind"] == "measure" && n["name"] == "Revenue");
    let rel = find(rev, |n| n["kind"] == "relationship");
    assert_eq!(rel["function"], "RELATED");
    assert_eq!(
        (&rel["from"], &rel["to"]),
        (&json!("Sales[ProductKey]"), &json!("Product[ProductKey]"))
    );
    // Product[Price] → Product's query → the shared query Raw Products → its entered table
    let price = find(rev, |n| n["kind"] == "column" && n["name"] == "Price");
    let raw = find(price, |n| {
        n["kind"] == "query_column" && n["query"] == "Raw Products"
    });
    assert_eq!(find(raw, |n| n["kind"] == "source")["column"], "Price");
    // Sales[Net] is met twice under Revenue? once: each object is expanded once
    let nets = nodes(tree)
        .into_iter()
        .filter(|n| n["kind"] == "column" && n["name"] == "Net" && n.get("children").is_some())
        .count();
    assert_eq!(nets, 1);
}

#[test]
fn measures_that_read_each_other_end_in_a_cycle_mark_and_the_tree_stays_bounded() {
    let mut s = session();
    let v = run(&mut s, json!({"measure": "A"}));
    let tree = &v["tree"];
    let b = find(tree, |n| n["name"] == "B");
    let again = find(b, |n| n["name"] == "A" && n.get("cycle").is_some());
    assert!(again.get("children").is_none(), "{again:#}");
    assert!(v["nodes"].as_u64().unwrap() < 10, "{v:#}");
    // the depth limit cuts the tree and says so
    let v = run(&mut s, json!({"field": "[Total Net]", "depth": 2}));
    assert_eq!(v["truncated"], true, "{v:#}");
}

#[test]
fn bad_targets_are_refused() {
    let mut s = session();
    for p in [
        json!({}),
        json!({"field": "[Nope]"}),
        json!({"column": "Amount"}),
        json!({"field": "[Total Net]", "depth": 0}),
        json!({"page": "Page 1", "visual": "v1", "field": "[Total Net]"}),
    ] {
        assert!(s.execute("model.lineage", &p).is_err(), "{p}");
    }
}

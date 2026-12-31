//! Manage aggregations: `table.set_aggregations` writes each column's `alternateOf` as TMSL and
//! TMDL hold it, refuses what Desktop's dialog refuses (Microsoft Learn, User-defined
//! aggregations), hides the aggregation table, is one undo step, and TMDL, TMSL and PBIX keep the
//! mappings; the snapshot shows them.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const SQL: &str =
    "let Source = Sql.Database(\"srv.example\", \"db\"), T = Source{[Schema=\"dbo\",Item=\"T\"]}[Data] in T";

/// Sales (DirectQuery: ProductKey, Amount, Name) many-to-one Product (DirectQuery); Notes
/// (Import, #table); Agg (Import, #table: ProductKey, Amount, Rows, Label), the aggregation table.
fn model() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for (table, cols) in [
        (
            "Sales",
            &[("ProductKey", "int64"), ("Amount", "double"), ("Name", "string")][..],
        ),
        ("Product", &[("ProductKey", "int64")][..]),
    ] {
        run(
            &mut s,
            "table.add",
            json!({"name": table, "partition": {"source_type": "m", "expression": SQL}}),
        );
        for (c, ty) in cols {
            run(
                &mut s,
                "column.add",
                json!({"table": table, "name": c, "data_type": ty}),
            );
        }
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": table, "mode": "directQuery"}),
        );
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[ProductKey]", "to": "Product[ProductKey]"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Notes", "m": "#table(type table [Id = Int64.Type], {{1}, {2}})"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Agg", "m": "#table(type table [ProductKey = Int64.Type, Amount = number, \
               Rows = Int64.Type, Label = text], {{1, 2.5, 3, \"a\"}})"}),
    );
    s
}

fn column<'a>(s: &'a Session, table: &str, name: &str) -> &'a bicraft_model::Column {
    s.model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .find(|t| t.name == table)
        .unwrap()
        .columns
        .iter()
        .find(|c| c.name == name)
        .unwrap()
}

fn snap_table(s: &Session, table: &str) -> Value {
    s.snapshot()["model"]["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == table)
        .unwrap()
        .clone()
}

fn snap_aggregation(s: &Session, table: &str, col: &str) -> Value {
    snap_table(s, table)["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == col)
        .unwrap()
        .get("aggregation")
        .cloned()
        .unwrap_or(Value::Null)
}

fn set_all(s: &mut Session) -> Value {
    run(
        s,
        "table.set_aggregations",
        json!({"table": "Agg", "precedence": 5, "columns": [
            {"column": "ProductKey", "summarization": "Group by", "base_table": "Sales", "base_column": "ProductKey"},
            {"column": "Amount", "summarization": "sum", "base_table": "Sales", "base_column": "Amount"},
            {"column": "Rows", "summarization": "count_table_rows", "base_table": "Sales"},
        ]}),
    )
}

#[test]
fn set_aggregations_writes_alternate_of_hides_the_table_and_undoes_in_one_step() {
    let mut s = model();
    let out = set_all(&mut s);
    assert_eq!(out["hidden"], true, "{out}");
    assert_eq!(out["precedence"], 5, "{out}");
    assert_eq!(
        column(&s, "Agg", "ProductKey").extra["alternateOf"],
        json!({"baseColumn": {"table": "Sales", "column": "ProductKey"}, "summarization": "groupBy"})
    );
    assert_eq!(
        column(&s, "Agg", "Amount").extra["alternateOf"],
        json!({"baseColumn": {"table": "Sales", "column": "Amount"}, "summarization": "sum"})
    );
    // Count table rows: the detail table, counted
    assert_eq!(
        column(&s, "Agg", "Rows").extra["alternateOf"],
        json!({"baseTable": "Sales", "summarization": "count"})
    );
    assert!(!column(&s, "Agg", "Label").extra.contains_key("alternateOf"));
    let t = snap_table(&s, "Agg");
    assert_eq!(t["hidden"], true);
    assert_eq!(t["aggregation_precedence"], 5);
    assert_eq!(
        snap_aggregation(&s, "Agg", "Rows"),
        json!({"summarization": "countTableRows", "base_table": "Sales", "base_column": null})
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(!column(&s, "Agg", "Amount").extra.contains_key("alternateOf"));
    assert_eq!(snap_table(&s, "Agg")["hidden"], false);
    assert_eq!(snap_aggregation(&s, "Agg", "ProductKey"), Value::Null);
}

/// An aggregation table related to a dimension by a column that no entry maps is told: nothing says that its key is the
/// detail table's.
#[test]
fn a_relationship_whose_key_is_not_mapped_is_told() {
    let mut s = model();
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Agg[ProductKey]", "to": "Product[ProductKey]"}),
    );
    let mut set = |columns: Value| {
        let out = run(
            &mut s,
            "table.set_aggregations",
            json!({"table": "Agg", "columns": columns}),
        );
        out["warnings"].to_string()
    };
    let sum =
        json!({"column": "Amount", "summarization": "sum", "base_table": "Sales", "base_column": "Amount"});
    let told = set(json!([sum]));
    assert!(
        told.contains("Agg[ProductKey]") && told.contains("Sales[ProductKey]"),
        "{told}"
    );
    let key = json!({"column": "ProductKey", "summarization": "groupBy", "base_table": "Sales", "base_column": "ProductKey"});
    let told = set(json!([key]));
    assert!(!told.contains("no groupBy entry"), "{told}");
}

#[test]
fn none_removes_a_mapping_and_unlisted_columns_keep_theirs() {
    let mut s = model();
    set_all(&mut s);
    run(
        &mut s,
        "table.set_aggregations",
        json!({"table": "Agg", "columns": [{"column": "Amount", "summarization": "none"}]}),
    );
    assert!(!column(&s, "Agg", "Amount").extra.contains_key("alternateOf"));
    assert!(column(&s, "Agg", "Rows").extra.contains_key("alternateOf"));
}

#[test]
fn rules_refuse_what_the_dialog_refuses() {
    let entry = |c: &str, summ: &str, bt: Option<&str>, bc: Option<&str>| json!({"column": c, "summarization": summ, "base_table": bt, "base_column": bc});
    for (cols, want) in [
        (
            vec![entry("Amount", "average", Some("Sales"), Some("Amount"))],
            "unknown summarization",
        ),
        (vec![entry("Amount", "sum", None, None)], "needs a detail table"),
        (
            vec![entry("Amount", "sum", Some("Sales"), None)],
            "needs a detail column",
        ),
        (
            vec![entry("Rows", "countTableRows", Some("Sales"), Some("Amount"))],
            "give no detail column",
        ),
        (
            vec![entry("Amount", "sum", Some("Agg"), Some("Amount"))],
            "another table than",
        ),
        (
            vec![entry("Amount", "sum", Some("Notes"), Some("Id"))],
            "is Import",
        ),
        (
            vec![entry("Amount", "sum", Some("Sales"), Some("Nope"))],
            "no column named",
        ),
        (
            vec![entry("Amount", "sum", Some("Nowhere"), Some("Amount"))],
            "no table named",
        ),
        // Sum, Min, Max and Group by keep the data type
        (
            vec![entry("Amount", "max", Some("Sales"), Some("ProductKey"))],
            "same data type",
        ),
        (
            vec![entry("Label", "groupBy", Some("Sales"), Some("ProductKey"))],
            "same data type",
        ),
        // Count and Count table rows need a whole number column
        (
            vec![entry("Amount", "count", Some("Sales"), Some("Name"))],
            "whole number",
        ),
        (
            vec![entry("Label", "countTableRows", Some("Sales"), None)],
            "whole number",
        ),
        (
            vec![
                entry("Rows", "countTableRows", Some("Sales"), None),
                entry("ProductKey", "count", Some("Sales"), Some("ProductKey")),
                entry("Rows", "none", None, None),
            ],
            "given twice",
        ),
        (
            vec![
                entry("ProductKey", "count", Some("Sales"), Some("Amount")),
                entry("Rows", "count", Some("Sales"), Some("Amount")),
            ],
            "duplicate aggregations",
        ),
    ] {
        let mut s = model();
        let e = s
            .execute(
                "table.set_aggregations",
                &json!({"table": "Agg", "columns": cols}),
            )
            .unwrap_err();
        assert!(e.contains(want), "{cols:?}: {e}");
        // nothing written
        assert!(
            s.model
                .as_ref()
                .unwrap()
                .tables
                .iter()
                .all(|t| t.columns.iter().all(|c| !c.extra.contains_key("alternateOf"))),
            "{cols:?}"
        );
    }
}

#[test]
fn chained_aggregations_are_refused_both_ways() {
    let mut s = model();
    set_all(&mut s);
    // a second aggregation table over Agg: Agg has aggregations itself
    run(
        &mut s,
        "table.add",
        json!({"name": "Agg2", "partition": {"source_type": "m", "expression": SQL}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Agg2", "name": "Total", "data_type": "double"}),
    );
    run(
        &mut s,
        "table.set_storage_mode",
        json!({"table": "Agg2", "mode": "directQuery"}),
    );
    let e = s
        .execute(
            "table.set_aggregations",
            &json!({"table": "Agg2", "columns": [{"column": "Total", "summarization": "sum", "base_table": "Agg", "base_column": "Amount"}]}),
        )
        .unwrap_err();
    assert!(e.contains("chained"), "{e}");
    // Sales, the detail table of Agg, cannot become an aggregation table itself (over Agg2)
    let e = s
        .execute(
            "table.set_aggregations",
            &json!({"table": "Sales", "columns": [{"column": "Amount", "summarization": "sum", "base_table": "Agg2", "base_column": "Total"}]}),
        )
        .unwrap_err();
    assert!(e.contains("chained"), "{e}");
}

#[test]
fn aggregations_are_saved_to_tmdl_tmsl_and_pbix() {
    let tmp = TempDir::new("engine-user-aggs-save");
    for (format, file) in [
        ("pbip-tmdl", "Tmdl.pbip"),
        ("pbip-tmsl", "Tmsl.pbip"),
        ("pbix", "shop.pbix"),
    ] {
        let mut s = model();
        set_all(&mut s);
        let path = tmp.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        assert_eq!(back.model_error, None, "{format}");
        for c in ["ProductKey", "Amount", "Rows", "Label"] {
            assert_eq!(
                column(&back, "Agg", c).extra.get("alternateOf"),
                column(&s, "Agg", c).extra.get("alternateOf"),
                "{format} {c}"
            );
        }
        assert_eq!(snap_table(&back, "Agg")["aggregation_precedence"], 5, "{format}");
        assert_eq!(snap_table(&back, "Agg")["hidden"], true, "{format}");
    }
}

#[test]
fn aggregations_are_added_to_and_removed_from_an_opened_pbix() {
    let tmp = TempDir::new("engine-user-aggs-pbix");
    let path = tmp.path().join("shop.pbix");
    let mut s = model();
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "empty_tables": true}),
    );
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    set_all(&mut s);
    run(&mut s, "file.save", json!({}));
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path}));
    assert_eq!(
        snap_aggregation(&back, "Agg", "Amount"),
        json!({"summarization": "sum", "base_table": "Sales", "base_column": "Amount"})
    );
    assert_eq!(
        snap_aggregation(&back, "Agg", "Rows"),
        json!({"summarization": "countTableRows", "base_table": "Sales", "base_column": null})
    );
    run(
        &mut back,
        "table.set_aggregations",
        json!({"table": "Agg", "columns": [{"column": "Amount", "summarization": ""}]}),
    );
    run(&mut back, "file.save", json!({}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    assert_eq!(snap_aggregation(&again, "Agg", "Amount"), Value::Null);
    assert_eq!(
        snap_aggregation(&again, "Agg", "ProductKey")["summarization"],
        "groupBy"
    );
}

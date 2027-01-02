//! Tests of the calculated tables computed before a project's first refresh
//! (`Ctx::computed_table`): their rows, what a model edit does to them, a table that needs
//! itself, a long chain, and View as.

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The first column of `query`'s rows.
fn first(s: &mut Session, query: &str) -> Vec<Value> {
    let r = run(s, "dax.evaluate", json!({"query": query}));
    r["results"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.as_object().unwrap().values().next().unwrap().clone())
        .collect()
}

/// A new model whose tables were loaded and never refreshed: Sales over two years.
fn loaded() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "#table(type table [Day = date, Region = text, Amount = Int64.Type], \
             {{#date(2024, 3, 1), \"North\", 10}, {#date(2024, 7, 9), \"South\", 5}, \
             {#date(2025, 2, 2), \"North\", 7}})";
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": m}]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    s
}

#[test]
fn a_date_table_filters_the_loaded_rows_before_any_refresh() {
    let mut s = loaded();
    run(
        &mut s,
        "model.add_date_table",
        json!({"name": "Dates", "relate_to": ["Sales[Day]"]}),
    );
    let q = "EVALUATE SELECTCOLUMNS(VALUES(Dates[Year]), \"t\", [Total]) ORDER BY [t]";
    assert_eq!(first(&mut s, q), [json!(7), json!(15)]);
    let q = "EVALUATE ROW(\"n\", COUNTROWS(Dates))";
    assert_eq!(first(&mut s, q), [json!(366 + 365)]);
}

#[test]
fn an_edit_of_what_a_calculated_table_reads_computes_it_again() {
    let mut s = loaded();
    run(
        &mut s,
        "table.import",
        json!({"name": "Tops", "dax": "ADDCOLUMNS(VALUES(Sales[Region]), \"T\", [Total])"}),
    );
    let q = "EVALUATE SELECTCOLUMNS(Tops, \"t\", Tops[T]) ORDER BY [t]";
    assert_eq!(first(&mut s, q), [json!(5), json!(17)]);
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "2 * SUM(Sales[Amount])"}),
    );
    assert_eq!(first(&mut s, q), [json!(10), json!(34)]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(first(&mut s, q), [json!(5), json!(17)]);
}

/// Tables `T0`…: each one's DAX expression, as a file may hold them.
fn calculated(expressions: &[String]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Loop"}));
    let m = s.model.as_mut().unwrap();
    for (i, e) in expressions.iter().enumerate() {
        let mut t = bicraft_model::Table {
            name: format!("T{i}"),
            ..Default::default()
        };
        t.columns.push(bicraft_model::Column {
            name: "X".into(),
            data_type: bicraft_model::DataType::Int64,
            source_column: Some("[X]".into()),
            ..Default::default()
        });
        t.partitions.push(bicraft_model::Partition {
            name: "p".into(),
            source_type: "calculated".into(),
            expression: Some(e.clone()),
            ..Default::default()
        });
        m.tables.push(t);
    }
    s
}

#[test]
fn a_table_that_needs_itself_or_a_long_chain_is_an_error() {
    let ask = |s: &mut Session, t: &str| {
        s.execute(
            "dax.evaluate",
            &json!({"query": format!("EVALUATE ROW(\"n\", COUNTROWS({t}))")}),
        )
    };
    let mut s = calculated(&[
        "FILTER(T1, T1[X] > 0)".into(),
        "FILTER(T0, T0[X] > 0)".into(),
        "FILTER(T2, T2[X] > 0)".into(),
    ]);
    for t in ["T0", "T2"] {
        let e = ask(&mut s, t).unwrap_err().to_string();
        assert!(e.contains("depends on itself"), "{e}");
    }
    // a chain: the first ones are computed, the last of a hostile one is refused
    let mut chain = vec!["SELECTCOLUMNS({1, 2}, \"X\", [Value])".to_string()];
    chain.extend((1..400).map(|i| format!("FILTER(T{0}, T{0}[X] > 0)", i - 1)));
    let mut s = calculated(&chain);
    let e = ask(&mut s, "T399").unwrap_err().to_string();
    assert!(e.contains("calculated tables"), "{e}");
    // a table is not refused for having been read too deep before
    ask(&mut s, "T20").unwrap_err();
    for t in ["T3", "T12", "T20"] {
        let n = ask(&mut s, t).unwrap();
        assert_eq!(n["results"][0]["rows"][0]["[n]"], json!(2), "{t}: {n}");
    }
}

/// A calculated table is computed without roles, as a refresh computes it: a role that hides
/// rows of the table it reads leaves its own rows whole.
#[test]
fn view_as_reads_the_calculated_table_as_computed_without_roles() {
    let mut s = loaded();
    run(
        &mut s,
        "table.import",
        json!({"name": "Copy", "dax": "SELECTCOLUMNS(Sales, \"A\", Sales[Amount] + 0)"}),
    );
    run(&mut s, "role.add", json!({"name": "North"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "North", "table": "Sales", "filter_expression": "Sales[Region] = \"North\""}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["North"]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Copied", "expression": "SUM(Copy[A])"}),
    );
    run(&mut s, "report.new", json!({}));
    for (field, want) in [("[Total]", 17.0), ("[Copied]", 22.0)] {
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
                   "fields": [{"role": "Values", "field": field}]}),
        );
        let name = r["visual"].as_str().unwrap();
        let snap = s.snapshot_with(&crate::SnapshotLimits {
            data_budget_ms: 60_000,
            ..crate::SnapshotLimits::default()
        });
        let v = snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == name)
            .unwrap();
        assert_eq!(
            v["data"]["rows"][0][0].as_f64(),
            Some(want),
            "{field}: {}",
            v["data"]
        );
    }
}

/// A fact leads to a calculated table that reads a calculated column of the fact: the column takes away the filters of
/// its row's whole expanded table but on its own columns, so it does not need that table, and none needs itself.
#[test]
fn a_fact_column_does_not_need_the_calculated_table_its_rows_lead_to() {
    let mut s = loaded();
    let m = s.model.as_mut().unwrap();
    let sales = m.table_mut("Sales").unwrap();
    for (name, data_type, e) in [
        (
            "In region",
            bicraft_model::DataType::Int64,
            "CALCULATE(SUM(Sales[Amount]), ALLEXCEPT(Sales, Sales[Region]))",
        ),
        (
            "Size",
            bicraft_model::DataType::String,
            "IF(Sales[In region] > 6, \"big\", \"small\")",
        ),
    ] {
        sales.columns.push(bicraft_model::Column {
            name: name.into(),
            data_type,
            expression: Some(e.into()),
            ..Default::default()
        });
    }
    run(
        &mut s,
        "table.import",
        json!({"name": "Places",
               "dax": "ADDCOLUMNS(DISTINCT(Sales[Region]), \"Big\", CALCULATE(COUNTROWS(Sales), Sales[Size] = \"big\"))"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Region]", "to": "Places[Region]"}),
    );
    let q = "EVALUATE SELECTCOLUMNS(Sales, \"t\", Sales[In region]) ORDER BY [t]";
    assert_eq!(first(&mut s, q), [json!(5), json!(17), json!(17)]);
    let q = "EVALUATE SELECTCOLUMNS(FILTER(Places, Places[Big] > 0), \"t\", Places[Region] & Places[Big])";
    assert_eq!(first(&mut s, q), [json!("North2")]);
}

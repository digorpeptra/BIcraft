//! Auto date/time applied (`auto_date.rs`, G106): `model.set {auto_date_time}` gives each date
//! column of an import table its hidden date table and variation, which DAX reads after a
//! refresh; a table loaded while it is on gets its tables too; turning it off removes them.

use bicraft_model::SemanticModel;
use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn model(s: &Session) -> &SemanticModel {
    s.model.as_ref().unwrap()
}

/// The auto date table a column's variation points to.
fn local_table(m: &SemanticModel, table: &str, column: &str) -> Option<String> {
    let c = m.table(table)?.column(column)?;
    let v = c.variations().into_iter().next()?;
    m.variation_table(table, column, &v).map(|t| t.name.clone())
}

/// Sales(Order Date, Ship Date, Amount) from 2023 to 2024; Ship(Day) on the one side of
/// Sales[Ship Date]; Clock(At) a time column.
fn shop() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": "#table(type table [Order Date = date, Ship Date = date, Amount = number], \
               {{#date(2023, 3, 4), #date(2023, 3, 6), 10}, {#date(2024, 11, 30), #date(2024, 12, 2), 30}})"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Ship", "m": "#table(type table [Day = date], {{#date(2023, 3, 6)}, {#date(2024, 12, 2)}})"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Clock", "m": "#table(type table [At = time], {{#time(10, 30, 0)}})"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Ship Date]", "to": "Ship[Day]"}),
    );
    s
}

#[test]
fn auto_date_time_gives_each_date_column_its_hidden_date_table() {
    let dir = TempDir::new("auto-date");
    let mut s = shop();
    let r = run(&mut s, "model.set", json!({"auto_date_time": true}));
    assert_eq!(r["auto_date_time"], true, "{r}");
    let mut added: Vec<String> = r["auto_date_tables"]["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            format!(
                "{}[{}]",
                a["table"].as_str().unwrap(),
                a["column"].as_str().unwrap()
            )
        })
        .collect();
    added.sort();
    // the many side of a relationship and a time column get none
    assert_eq!(added, ["Sales[Order Date]", "Ship[Day]"], "{r}");
    let m = model(&s);
    let ldt = local_table(m, "Sales", "Order Date").expect("a variation to the local table");
    let t = m.table(&ldt).unwrap();
    assert!(ldt.starts_with("LocalDateTable_") && t.is_hidden);
    assert_eq!(t.extra["showAsVariationsOnly"], true);
    assert!(m.relationships.iter().any(|x| x.to_table == ldt
        && x.from_column == "Order Date"
        && x.extra["joinOnDateBehavior"] == "datePartOnly"));
    assert!(local_table(m, "Sales", "Ship Date").is_none());
    assert!(
        m.table("Clock")
            .unwrap()
            .column("At")
            .unwrap()
            .variations()
            .is_empty()
    );
    assert_eq!(
        m.annotations
            .iter()
            .find(|a| a.name == "__PBI_TimeIntelligenceEnabled")
            .unwrap()
            .value,
        "1"
    );
    // a measure reads a level through the variation
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Last Year", "expression": "MAX('Sales'[Order Date].[Year])"}),
    );

    // saved and refreshed, the local table holds the full years of the column's dates
    let path = dir.path().join("Shop.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path.to_string_lossy(), "format": "pbip-tmdl"}),
    );
    run(&mut s, "model.refresh", json!({}));
    let q = format!(
        "EVALUATE ROW(\"y\", [Last Year], \"n\", COUNTROWS('{ldt}'), \"q\", MAX('Sales'[Order Date].[Quarter]))"
    );
    let r = run(&mut s, "dax.evaluate", json!({"query": q}));
    let row = &r["results"][0]["rows"][0];
    assert_eq!(row["[y]"].as_f64(), Some(2024.0), "{r}");
    // 2023 and 2024, whole years
    assert_eq!(row["[n]"], 365 + 366, "{r}");
    assert_eq!(row["[q]"], "Qtr 4", "{r}");

    // reopened, the variation still resolves
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(
        local_table(model(&back), "Sales", "Order Date").as_deref(),
        Some(ldt.as_str())
    );

    // a table loaded while auto date/time is on gets its tables at once
    let r = run(
        &mut s,
        "table.import",
        json!({"name": "Returns", "m": "#table(type table [Returned = date], {{#date(2024, 5, 1)}})"}),
    );
    assert!(local_table(model(&s), "Returns", "Returned").is_some(), "{r}");
    // and so does a date column added by hand
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Due", "expression": "'Sales'[Order Date] + 30", "data_type": "dateTime"}),
    );
    assert!(local_table(model(&s), "Sales", "Due").is_some());
    let before = model(&s).tables.len();

    // turning it off is refused while DAX uses a local table, then removes them all with force
    let e = s
        .execute("model.set", &json!({"auto_date_time": false}))
        .unwrap_err();
    assert!(e.contains("Last Year"), "{e}");
    assert_eq!(model(&s).tables.len(), before);
    let r = run(
        &mut s,
        "model.set",
        json!({"auto_date_time": false, "force": true}),
    );
    assert_eq!(r["auto_date_time"], false, "{r}");
    let m = model(&s);
    assert!(m.tables.iter().all(|t| !t.name.starts_with("LocalDateTable_")));
    assert!(
        m.tables
            .iter()
            .all(|t| t.columns.iter().all(|c| c.variations().is_empty()))
    );
    assert_eq!(m.relationships.len(), 1, "the user's relationship stays");
    // off, a new date column gets nothing
    run(
        &mut s,
        "table.import",
        json!({"name": "More", "m": "#table(type table [When = date], {{#date(2024, 5, 1)}})"}),
    );
    assert!(local_table(model(&s), "More", "When").is_none());
}

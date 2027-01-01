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

/// The annotation `name` of a column, a table or a hierarchy's JSON.
fn note<'a>(annotations: &'a [bicraft_model::Annotation], name: &str) -> Option<&'a str> {
    annotations
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.value.as_str())
}

#[test]
fn auto_date_time_writes_desktops_template_table_and_column_shape() {
    // the shape Power BI Desktop 2.160 writes (docs/formats/dax-functions.md "Auto date/time
    // applied"): one private template table per model, and in each date table Desktop's format
    // strings and template ids
    let mut s = shop();
    run(&mut s, "model.set", json!({"auto_date_time": true}));
    let m = model(&s);
    let templates: Vec<_> = m
        .tables
        .iter()
        .filter(|t| t.name.starts_with("DateTableTemplate_"))
        .collect();
    assert_eq!(templates.len(), 1, "one template for two date tables");
    let template = templates[0];
    assert!(template.is_hidden && template.extra["isPrivate"] == true);
    assert_eq!(
        note(&template.annotations, "__PBI_TemplateDateTable"),
        Some("true")
    );
    assert!(template.extra.get("showAsVariationsOnly").is_none());
    assert!(
        m.relationships
            .iter()
            .all(|r| r.from_table != template.name && r.to_table != template.name),
        "the template is related to nothing"
    );
    let ldt = m.table(&local_table(m, "Sales", "Order Date").unwrap()).unwrap();
    let names = |t: &bicraft_model::Table| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(template), names(ldt));
    let partition = ldt.partitions[0].expression.as_deref().unwrap();
    assert!(
        partition.starts_with("Calendar(Date(Year(MIN('Sales'[Order Date])), 1, 1)"),
        "{partition}"
    );
    for t in [template, ldt] {
        let year = t.column("Year").unwrap();
        assert_eq!(year.format_string.as_deref(), Some("0"));
        assert_eq!(note(&year.annotations, "TemplateId"), Some("Year"));
        let date = t.column("Date").unwrap();
        assert_eq!(date.format_string.as_deref(), Some("General Date"));
        assert_eq!(
            note(&t.column("MonthNo").unwrap().annotations, "TemplateId"),
            Some("MonthNumber")
        );
        assert!(t.column("Month").unwrap().format_string.is_none());
        let hierarchy = &t.extra["hierarchies"][0];
        assert_eq!(
            hierarchy["annotations"][0]["value"], "DateHierarchy",
            "{hierarchy}"
        );
    }

    // a later date column gets its own table, not a second template; off removes the template too
    run(
        &mut s,
        "table.import",
        json!({"name": "Returns", "m": "#table(type table [Returned = date], {{#date(2024, 5, 1)}})"}),
    );
    let count = |s: &Session| {
        model(s)
            .tables
            .iter()
            .filter(|t| t.name.starts_with("DateTableTemplate_"))
            .count()
    };
    assert_eq!(count(&s), 1);
    let r = run(&mut s, "model.set", json!({"auto_date_time": false}));
    assert_eq!(count(&s), 0, "{r}");
}

/// A column that leaves the rules gives its hidden table back, with its relationship and variation.
#[test]
fn a_column_that_is_no_longer_a_date_of_its_own_loses_its_date_table() {
    let mut s = shop();
    run(&mut s, "model.set", json!({"auto_date_time": true}));
    let orders = local_table(model(&s), "Sales", "Order Date").unwrap();
    let days = local_table(model(&s), "Ship", "Day").unwrap();
    // the many side of a relationship
    let r = run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Order Date]", "to": "Ship[Day]", "active": false}),
    );
    assert!(r.to_string().contains(&format!("`{orders}` was removed")), "{r}");
    let m = model(&s);
    assert!(m.table(&orders).is_none() && m.relationships.iter().all(|r| r.to_table != orders));
    assert_eq!(local_table(m, "Sales", "Order Date"), None);
    assert!(m.table(&days).is_some(), "the other column keeps its own");
    assert_eq!(run(&mut s, "model.validate", json!({}))["valid"], true);
    // one undo takes both back
    run(&mut s, "edit.undo", json!({}));
    assert!(model(&s).table(&orders).is_some());
    // retyped, as the same edit
    run(
        &mut s,
        "column.set",
        json!({"table": "Sales", "name": "Order Date", "data_type": "string", "force": true}),
    );
    assert!(model(&s).table(&orders).is_none());
}

/// What a formula or a visual reads stays, and the answer says so.
#[test]
fn a_date_table_still_read_is_kept_and_said() {
    for (by, id, p) in [
        (
            "a formula",
            "measure.add",
            json!({"table": "Sales", "name": "Years", "expression": "COUNTROWS(VALUES(Sales[Order Date].[Year]))"}),
        ),
        (
            "the report",
            "visual.add",
            json!({"page": "Page 1", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": "Values", "field": "Sales[Amount]"}]}),
        ),
    ] {
        let mut s = shop();
        run(&mut s, "model.set", json!({"auto_date_time": true}));
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        run(
            &mut s,
            "page.rename",
            json!({"page": page, "display_name": "Page 1"}),
        );
        run(&mut s, id, p);
        if by == "the report" {
            let variation = json!({"PropertyVariationSource": {"Expression": {"SourceRef": {"Entity": "Sales"}},
                                                                "Name": "Variation", "Property": "Order Date"}});
            let level = json!({"HierarchyLevel": {"Expression": {"Hierarchy": {"Expression": variation,
                                                                               "Hierarchy": "Date Hierarchy"}}, "Level": "Year"}});
            s.report.as_mut().unwrap().pages[0].visuals[0].fields[0].field =
                bicraft_report::FieldRef::Other { raw: level };
        }
        let orders = local_table(model(&s), "Sales", "Order Date").unwrap();
        let r = run(
            &mut s,
            "relationship.add",
            json!({"from": "Sales[Order Date]", "to": "Ship[Day]", "active": false}),
        );
        assert!(
            r.to_string().contains(by) && r.to_string().contains("it is kept"),
            "{r}"
        );
        assert_eq!(local_table(model(&s), "Sales", "Order Date"), Some(orders));
    }
}

/// A refresh that takes the queries' columns gives a column that became a date its table, and
/// takes back those of a column retyped and of a column gone, in a project and in a PBIX.
#[test]
fn a_schema_refresh_follows_the_date_columns() {
    for file in ["Shop.pbip", "Shop.pbix"] {
        let dir = TempDir::new("auto-date-schema");
        // the query types its columns as a file says: what another person's edit of it gives
        let write = |flag: &str, row: &str| {
            std::fs::write(dir.path().join("flag.txt"), flag).unwrap();
            std::fs::write(dir.path().join("sales.csv"), format!("Order,Ship,Due\n{row}\n")).unwrap();
        };
        write("first", "2024-01-05,2024-02-06,7");
        let at = |f: &str| dir.path().join(f).display().to_string();
        let query = format!(
            "let Flag = Text.FromBinary(File.Contents(\"{}\")), \
             Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\"]), \
             Headers = Table.PromoteHeaders(Source), \
             First = Table.TransformColumnTypes(Headers, {{{{\"Order\", type date}}, {{\"Ship\", type date}}, {{\"Due\", Int64.Type}}}}, \"en-US\"), \
             Then = Table.TransformColumnTypes(Table.RemoveColumns(Headers, {{\"Ship\"}}), {{{{\"Order\", type text}}, {{\"Due\", type date}}}}, \"en-US\") \
             in if Flag = \"first\" then First else Then",
            at("flag.txt"),
            at("sales.csv")
        );
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        run(
            &mut s,
            "table.import",
            json!({"name": "Sales", "data_root": dir.path(),
                   "m": query}),
        );
        run(&mut s, "model.set", json!({"auto_date_time": true}));
        run(&mut s, "report.new", json!({}));
        let path = dir.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        let (order, ship) = (
            local_table(model(&s), "Sales", "Order").unwrap(),
            local_table(model(&s), "Sales", "Ship").unwrap(),
        );
        write("then", "x,2024-02-06,2025-03-07");
        let r = run(
            &mut s,
            "model.refresh",
            json!({"schema": true, "data_root": dir.path(), "force": true}),
        );
        let m = model(&s);
        let due = local_table(m, "Sales", "Due");
        assert!(due.is_some(), "{file}: {r}");
        assert!(
            m.table(&order).is_none() && m.table(&ship).is_none(),
            "{file}: {r}"
        );
        let years = run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"y\", MAX(Sales[Due].[Year]))"}),
        );
        assert!(years.to_string().contains("2025"), "{file}: {years}");
    }
}
